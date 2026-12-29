//! They need a database: `RANVIER_TEST_PG=postgres://… cargo test -- --ignored`.

use super::*;
use ranvier::{Caller, Mode, Scheduled, StoreError};
use sqlx::AssertSqlSafe;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::task::JoinHandle;
use tokio::time::sleep;

/// A schema of its own for a test.
struct Place {
    pool: PgPool,
    client: Client<PgStore>,
    name: String,
}

impl Place {
    async fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let count = COUNT.fetch_add(1, Ordering::SeqCst);
        let name = format!("retention_{}_{count}", now.as_micros());
        let url = std::env::var("RANVIER_TEST_PG").expect("RANVIER_TEST_PG names a database");
        let options: PgConnectOptions = url.parse().unwrap();
        let options = options.options([("search_path", &name)]);
        let pool = PgPoolOptions::new().max_connections(6);
        let pool = pool.connect_with(options).await.unwrap();
        run(&pool, &format!("CREATE SCHEMA {name}")).await;
        let client = create(&pool).await.unwrap();
        // Three sensors, one reading a minute, up to 32 days ago.
        run(
            &pool,
            "INSERT INTO reading (sensor, taken_at, value)
             SELECT 's' || n % 3, now() - interval '32 days' + n * interval '1 minute', n
             FROM generate_series(1, 5000) AS n",
        )
        .await;
        Self { pool, client, name }
    }

    async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.pool).await.unwrap()
    }

    async fn schedule(&self) -> Scheduled {
        let mut all = self.client.schedules().await.unwrap();
        assert_eq!(all.len(), 1);
        all.remove(0)
    }

    async fn clean_up(self) {
        run(&self.pool, &format!("DROP SCHEMA {} CASCADE", self.name)).await;
    }
}

async fn run(pool: &PgPool, sql: &str) {
    let sql = AssertSqlSafe(sql.to_owned());
    sqlx::query(sql).execute(pool).await.unwrap();
}

/// Two processes of the service.
struct Service([(oneshot::Sender<()>, JoinHandle<Ended>); 2]);

type Ended = std::result::Result<(), StoreError>;

impl Service {
    fn new(client: &Client<PgStore>) -> Self {
        Self([(); 2].map(|()| {
            let (stop, stopped) = oneshot::channel();
            let runner = runner(client).run(async { _ = stopped.await });
            (stop, tokio::spawn(runner))
        }))
    }

    async fn ends(self) {
        for (stop, runner) in self.0 {
            drop(stop);
            runner.await.unwrap().unwrap();
        }
    }
}

/// Lets the night come now.
async fn night(place: &Place) {
    while place.client.schedules().await.unwrap().is_empty() {
        sleep(Duration::from_millis(5)).await;
    }
    run(
        &place.pool,
        "UPDATE app_schedule SET next_at = date_trunc('second', now())",
    )
    .await;
    let look = place.client.set_mode(Mode::Open, "look now");
    look.await.unwrap();
}

/// The processes end again and again meanwhile, and others go on.
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_night_is_done_once() {
    let place = Place::new().await;
    let mut service = Service::new(&place.client);
    night(&place).await;
    let mut rounds = 0;
    while place.count("SELECT count(*) FROM retention_log").await == 0 {
        sleep(Duration::from_millis(5 * rounds)).await;
        service.ends().await;
        service = Service::new(&place.client);
        rounds += 1;
    }
    service.ends().await;
    let count = async |sql| place.count(sql).await;
    assert_eq!(count("SELECT count(*) FROM app_execution").await, 1);
    let summed = count("SELECT sum(readings)::int8 FROM reading_daily").await;
    assert_eq!(count("SELECT readings FROM retention_log").await, summed);
    assert!((2870..=2890).contains(&summed), "two days: {summed}");
    assert_eq!(count("SELECT count(*) FROM reading").await, 5000 - summed);
    let left = count("SELECT sum(value)::int8 FROM reading").await;
    let total = count("SELECT sum(total)::int8 FROM reading_daily").await;
    assert_eq!(left + total, 5000 * 5001 / 2);
    place.clean_up().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_night_that_is_left_out() {
    let place = Place::new().await;
    let service = Service::new(&place.client);
    night(&place).await;
    let id = loop {
        if let Some(last) = place.schedule().await.last {
            break last;
        }
        sleep(Duration::from_millis(5)).await;
    };
    let done = place.client.wait(&retention(), &id).await.unwrap();
    assert!(matches!(done, Outcome::Ended(End::Completed(_))));

    let client = place.client.by(Caller::new("kim"));
    let why = "the auditors want to see the readings";
    client.hold_schedule("nightly", why).await.unwrap();
    night(&place).await;
    sleep(Duration::from_millis(300)).await;
    let mut shown = Vec::new();
    show(&client, &mut shown).await.unwrap();
    let shown = String::from_utf8(shown).unwrap();
    let expected = format!("nightly (10 0 * * * Asia/Seoul): {why}, last {id}\n");
    assert_eq!(shown, expected);

    client.release_schedule("nightly").await.unwrap();
    while place.schedule().await.next.is_none() {
        sleep(Duration::from_millis(5)).await;
    }
    let count = "SELECT count(*) FROM app_execution";
    assert_eq!(place.count(count).await, 1);
    service.ends().await;
    place.clean_up().await;
}

/// As the guide says it, before any process is started.
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn the_schedules_of_a_restored_database() {
    let place = Place::new().await;
    let service = Service::new(&place.client);
    night(&place).await;
    service.ends().await;
    let before = place.count("SELECT count(*) FROM app_execution").await;
    run(
        &place.pool,
        "UPDATE app_schedule SET next_at = now() - interval '3 days'",
    )
    .await;
    run(
        &place.pool,
        "UPDATE app_schedule SET held = true, held_reason = 'restored'",
    )
    .await;

    let service = Service::new(&place.client);
    sleep(Duration::from_millis(300)).await;
    let schedule = place.schedule().await;
    assert_eq!(schedule.reason.as_deref(), Some("restored"));
    place.client.release_schedule("nightly").await.unwrap();
    while place.schedule().await.next.is_none() {
        sleep(Duration::from_millis(5)).await;
    }
    let after = place.count("SELECT count(*) FROM app_execution").await;
    assert_eq!(after, before, "nothing is made up for");
    service.ends().await;
    place.clean_up().await;
}
