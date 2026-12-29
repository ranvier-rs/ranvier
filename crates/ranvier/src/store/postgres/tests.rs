//! What only a database can do and suffer. These tests need one:
//! `RANVIER_TEST_PG=postgres://… cargo test -- --include-ignored`.

use super::*;
use crate::caller::Caller;
use crate::client::{Client, End, Held, Outcome, StartError, Started};
use crate::flow::{Flow, node};
use crate::look::Filter;
use crate::machine::plan::Retry;
use crate::operate::tests::written_only_once;
use crate::operate::{ActError, Acted, Action};
use crate::runner::deaths::{self, App, Begun, Case, Doing, Effect, World, does, undoes};
use crate::runner::{Flows, Runner};
use crate::step::{Cx, Failure, Round};
use crate::upgrade::Upgrade;
use std::sync::atomic::{AtomicU32, Ordering};
use tokio::sync::{Semaphore, SemaphorePermit, oneshot};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{Instant, sleep, timeout};

/// The connections that the tests may have at the same time. A server takes 100
/// if nobody told it otherwise. The rest is for what a test opens beside its
/// place, and for connections that the server has yet to see end.
static SEATS: Semaphore = Semaphore::const_new(72);

/// Waits until a store with a pool of this size may be opened.
async fn seats(size: u32) -> SemaphorePermit<'static> {
    // A store has two connections of its own.
    SEATS.acquire_many(size + 2).await.unwrap()
}

/// Tables of its own for one test. They stay if the test fails.
struct Place {
    pool: PgPool,
    store: PgStore,
    prefix: String,
    _seats: SemaphorePermit<'static>,
}

fn options() -> sqlx::postgres::PgConnectOptions {
    let url = std::env::var("RANVIER_TEST_PG").expect("RANVIER_TEST_PG names a database");
    let options: sqlx::postgres::PgConnectOptions = url.parse().unwrap();
    // The server does not go down in these tests, so nothing waits for the disk.
    options.options([("synchronous_commit", "off")])
}

async fn pool(size: u32) -> PgPool {
    let pool = PgPoolOptions::new().max_connections(size);
    pool.connect_with(options()).await.unwrap()
}

async fn place(size: u32) -> Place {
    let seats = seats(size).await;
    let pool = pool(size).await;
    let prefix = format!("t{}", Uuid::new_v4().simple());
    let store = PgStore::create(pool.clone(), &prefix).await.unwrap();
    let table = format!(
        "CREATE TABLE {prefix}_did (at int8, execution text, step text, undo bool, key text, value int8)"
    );
    sqlx::query(AssertSqlSafe(table))
        .execute(&pool)
        .await
        .unwrap();
    Place {
        pool,
        store,
        prefix,
        _seats: seats,
    }
}

impl Place {
    async fn run(&self, sql: &str) {
        let sql = sql.replace("{t}", &self.prefix);
        let run = sqlx::raw_sql(AssertSqlSafe(sql));
        run.execute(&self.pool).await.unwrap();
    }

    async fn ask<T>(&self, sql: &str) -> T
    where
        T: Send + Unpin + for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres>,
    {
        let sql = sql.replace("{t}", &self.prefix);
        let ask = sqlx::query_scalar(AssertSqlSafe(sql));
        ask.fetch_one(&self.pool).await.unwrap()
    }

    fn world(&self) -> World {
        let mut world = World::default();
        world.table = Some(EffectTable {
            pool: self.pool.clone(),
            prefix: self.prefix.clone(),
        });
        world
    }

    async fn clean_up(self) {
        let tables = [
            "execution",
            "record",
            "plan",
            "runner",
            "schedule",
            "format",
            "did",
        ];
        let names = tables.map(|table| format!("{}_{table}", self.prefix));
        self.run(&format!("DROP TABLE {} CASCADE", names.join(", ")))
            .await;
        // The next test may have the connections once they are gone. A client that
        // the test still has keeps one, and nobody waits for that.
        let own = self.store.shared.own.clone();
        drop(self.store);
        let gone = async { tokio::join!(self.pool.close(), own.close()) };
        _ = timeout(Duration::from_secs(1), gone).await;
    }
}

/// The effects of the steps with SQL.
pub(crate) struct EffectTable {
    pool: PgPool,
    prefix: String,
}

impl EffectTable {
    pub(crate) async fn effects(&self, execution: &str) -> Vec<Effect> {
        let sql = format!(
            "SELECT at, step, undo, key, value FROM {}_did
             WHERE execution = $1 OR starts_with(execution, '~' || $1 || '~')",
            self.prefix
        );
        let rows: Vec<(i64, String, bool, String, i64)> = sqlx::query_as(AssertSqlSafe(sql))
            .bind(execution)
            .fetch_all(&self.pool)
            .await
            .unwrap();
        let effect = |(at, step, undo, key, value)| Effect {
            at,
            step,
            undo,
            key,
            value: u32::try_from(value).unwrap(),
        };
        rows.into_iter().map(effect).collect()
    }
}

async fn writes(
    cx: &Cx<App>,
    tx: &mut Tx,
    step: &str,
    undo: bool,
    value: u32,
) -> Result<(), Failure> {
    let table = cx.world.table.as_ref().unwrap();
    let sql = format!(
        "INSERT INTO {}_did VALUES ($1, $2, $3, $4, $5, $6)",
        table.prefix
    );
    let act = async |effect: &Effect| {
        sqlx::query(AssertSqlSafe(sql))
            .bind(effect.at)
            .bind(cx.execution_id())
            .bind(&effect.step)
            .bind(effect.undo)
            .bind(&effect.key)
            .bind(i64::from(effect.value))
            .execute(&mut **tx)
            .await
            .map(drop)
            .map_err(Failure::database)
    };
    cx.effect(step, undo, cx.idempotency_key(), value, act)
        .await
}

fn does_tx(step: &'static str) -> impl Fn(Cx<App>, Tx, u32) -> Doing<u32> {
    move |cx, mut tx, value| {
        Box::pin(async move {
            writes(&cx, &mut tx, step, false, value + 1).await?;
            Ok(value + 1)
        })
    }
}

fn undoes_tx(step: &'static str) -> impl Fn(Cx<App>, Tx, u32, u32) -> Doing<()> {
    move |cx, mut tx, _, value| {
        Box::pin(async move { writes(&cx, &mut tx, step, true, value).await })
    }
}

fn refuses_tx(_: Cx<App>, _: Tx, _: u32) -> Doing<u32> {
    Box::pin(async { Err(Failure::refused("no")) })
}

/// The same, but it tells in another way how far it has come.
#[allow(clippy::type_complexity)]
fn listed_rounds(
    step: &'static str,
) -> impl Fn(Cx<App>, Tx, u32, Option<Vec<u32>>) -> Doing<Round<Vec<u32>, u32>> {
    move |cx, tx, value, position| {
        let round = rounds(step)(cx, tx, value, position.map(|list| list[0]));
        Box::pin(async move {
            Ok(match round.await? {
                Round::More(round) => Round::More(vec![round]),
                Round::Done(value) => Round::Done(value),
            })
        })
    }
}

/// Three rounds with an effect, and one more that ends.
fn rounds(step: &'static str) -> impl Fn(Cx<App>, Tx, u32, Option<u32>) -> Doing<Round<u32, u32>> {
    move |cx, mut tx, value, round| {
        Box::pin(async move {
            let round = round.unwrap_or(0);
            if round == 3 {
                return Ok(Round::Done(value + 1));
            }
            let step = format!("{step}/{round}");
            writes(&cx, &mut tx, &step, false, value).await?;
            Ok(Round::More(round + 1))
        })
    }
}

fn cases() -> Vec<Case> {
    let line = Begun::new("sql-line")
        .step("a", does("a"))
        .undo(undoes("a"))
        .step_tx("b", does_tx("b"))
        .undo_tx(undoes_tx("b"))
        .repeat_tx("c", rounds("c"))
        .step("d", does("d"))
        .build();
    let refused = Begun::new("sql-refused")
        .step_tx("a", does_tx("a"))
        .undo_tx(undoes_tx("a"))
        .step("b", does("b"))
        .undo_tx(undoes_tx("b"))
        .step_tx("c", refuses_tx)
        .build();
    let only = Begun::new("sql-only")
        .step_tx("a", does_tx("a"))
        .undo_tx(undoes_tx("a"))
        .step_tx("b", does_tx("b"))
        .undo_tx(undoes_tx("b"))
        .step_tx("c", refuses_tx)
        .build();
    let left = Begun::new("x")
        .step_tx("x1", does_tx("l/x/x1"))
        .step_tx("x2", does_tx("l/x/x2"))
        .build();
    let right = Begun::new("y").repeat_tx("y1", rounds("l/y/y1")).build();
    let lanes = Begun::new("sql-lanes")
        .all("l", (left, right))
        .step_tx("sum", |cx, tx, (x, y): (u32, u32)| {
            does_tx("sum")(cx, tx, x + y)
        })
        .build();
    // The start of the other execution is in the transaction of a step.
    let child = Begun::new("child").step_tx("c", does_tx("c")).build();
    let parent = |name| {
        Begun::new(name)
            .step_tx("a", does_tx("a"))
            .undo_tx(undoes_tx("a"))
            .child("c", &child)
            .undo_tx(undoes_tx("c"))
    };
    let starts = parent("sql-starts").step_tx("d", does_tx("d")).build();
    let takes_back = parent("sql-takes-back").step_tx("d", refuses_tx).build();
    let version = |name, last: fn(Cx<App>, Tx, u32) -> Doing<u32>| {
        let begun = || {
            Begun::new(name)
                .step_tx("a", does_tx("a"))
                .undo_tx(undoes_tx("a"))
        };
        let one = begun().repeat_tx("c", rounds("c")).step_tx("d", last);
        let two = begun().version("2").repeat_tx("c", listed_rounds("c"));
        let upgrade = Upgrade::from("1").position("c", |round: u32| Ok(vec![round]));
        let two = two.step_tx("d", last).upgrade(upgrade);
        (one.build(), two.build())
    };
    let (one, two) = version("sql-versions", |cx, tx, value| does_tx("d")(cx, tx, value));
    vec![
        deaths::case(one, 5, true).then(two),
        deaths::case(line, 6, false),
        deaths::case(refused, 0, false),
        deaths::case(only, 0, true),
        deaths::case(lanes, 6, true),
        deaths::case(starts, 3, true).with(child.clone()),
        deaths::case(takes_back, 0, true).with(child),
    ]
}

/// The definitions side by side, each in tables of its own.
async fn play_all(play: impl AsyncFn(&Place, &Case) -> usize + Copy + Send + 'static, sql: bool) {
    let all = deaths::cases().into_iter().chain(cases());
    let local = tokio::task::LocalSet::new();
    let mut plays = JoinSet::new();
    for case in all.filter(|case| !sql || case.workflow.plan.name.starts_with("sql")) {
        let play = async move {
            let place = place(6).await;
            let plays = play(&place, &case).await;
            place.clean_up().await;
            plays
        };
        plays.spawn_local_on(play, &local);
    }
    let count = local.run_until(async { plays.join_all().await }).await;
    assert!(count.iter().all(|plays| *plays > 10), "{count:?}");
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn run_001_a_fault_at_every_moment_in_postgres() {
    let play = async |place: &Place, case: &Case| {
        deaths::one_fault(&place.store, || place.world(), case).await
    };
    play_all(play, false).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn run_001_two_faults_in_postgres() {
    let play = async |place: &Place, case: &Case| {
        deaths::two_faults(&place.store, || place.world(), case, 3).await
    };
    play_all(play, true).await;
}

// ---- One thing at a time.

type Plain = Flow<Place, u32, u32, u32, node::Start>;
type Workflow = crate::flow::Workflow<Arc<Place>, u32, u32>;
type Start = Flow<Arc<Place>, u32, u32, u32, node::Start>;

struct Running {
    stop: oneshot::Sender<()>,
    task: JoinHandle<Result<()>>,
}

fn run(store: &PgStore, place: &Arc<Place>, workflow: &Workflow) -> Running {
    let (stop, stopped) = oneshot::channel();
    let flows = Flows::new().with(workflow.clone());
    let runner = Runner::new(&Client::new(store.clone()), place.clone(), flows);
    let task = tokio::spawn(runner.run(async { _ = stopped.await }));
    Running { stop, task }
}

/// Runs one execution to where it stands.
async fn outcome(place: &Arc<Place>, workflow: &Workflow) -> Outcome<u32> {
    let running = run(&place.store, place, workflow);
    let client = Client::new(place.store.clone());
    client.start(workflow, "e", &1).await.unwrap();
    let waits = client.wait(workflow, "e");
    let outcome = timeout(Duration::from_secs(20), waits).await;
    running.stop.send(()).unwrap();
    running.task.await.unwrap().unwrap();
    outcome.expect("it takes too long").unwrap()
}

fn held(step: &str, reason: &str) -> Outcome<u32> {
    Outcome::Held(vec![Held {
        step: step.into(),
        reason: reason.into(),
    }])
}

const DONE: Outcome<u32> = Outcome::Ended(End::Completed(2));

async fn ends(place: Arc<Place>) {
    let Some(place) = Arc::into_inner(place) else {
        panic!("a step still has it")
    };
    place.clean_up().await;
}

async fn note(tx: &mut PgConnection, place: &Place, step: &str) -> Result<(), Failure> {
    let sql = format!("INSERT INTO {}_did (step) VALUES ($1)", place.prefix);
    let note = sqlx::query(AssertSqlSafe(sql)).bind(step);
    note.execute(tx).await.map(drop).map_err(Failure::database)
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_002_tables_are_created_only_when_asked() {
    let _seats = seats(8).await;
    let pool = pool(8).await;
    let prefix = format!("t{}", Uuid::new_v4().simple());
    let missing = PgStore::open(pool.clone(), &prefix).await;
    assert_eq!(missing.err(), Some(StoreError::NotInitialized));
    let bad = PgStore::create(pool.clone(), "a; DROP TABLE b").await;
    assert!(matches!(bad, Err(StoreError::Prefix(_))));
    let nowhere = PgStore::create(pool.clone(), "no_such_schema.app").await;
    let why = "there is no such schema".to_owned();
    assert_eq!(nowhere.err(), Some(StoreError::Prefix(why)));
    let create = || PgStore::create(pool.clone(), &prefix);
    let created = tokio::join!(create(), create(), create(), create());
    created.0.unwrap();
    created.1.unwrap();
    created.2.unwrap();
    created.3.unwrap();
    PgStore::open(pool.clone(), &prefix).await.unwrap();
    let next = format!("UPDATE {prefix}_format SET version = 2");
    sqlx::query(AssertSqlSafe(next))
        .execute(&pool)
        .await
        .unwrap();
    let later = PgStore::open(pool.clone(), &prefix).await;
    assert_eq!(later.err(), Some(StoreError::Format { found: 2 }));

    // In a schema, with quotes.
    let schema = format!("\"S {prefix}\"");
    let new = format!("CREATE SCHEMA {schema}");
    sqlx::query(AssertSqlSafe(new))
        .execute(&pool)
        .await
        .unwrap();
    let sql = PgStore::schema_sql(&format!("{schema}.app")).unwrap();
    sqlx::raw_sql(AssertSqlSafe(sql))
        .execute(&pool)
        .await
        .unwrap();
    PgStore::open(pool.clone(), &format!("{schema}.app"))
        .await
        .unwrap();
    let gone = format!(
        "DROP SCHEMA {schema} CASCADE; DROP TABLE {prefix}_execution, {prefix}_record, \
         {prefix}_plan, {prefix}_runner, {prefix}_format"
    );
    sqlx::raw_sql(AssertSqlSafe(gone))
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_003_the_connection_of_an_accident_is_ended() {
    static TRIES: AtomicU32 = AtomicU32::new(0);
    static PANICS: AtomicU32 = AtomicU32::new(0);
    static KEEPS: AtomicU32 = AtomicU32::new(0);
    /// Leaves a setting on the connection, a lock and a long statement.
    async fn slow(cx: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        let left = "SELECT set_config('application_name', 'left behind', false)";
        sqlx::query(left).execute(&mut *tx).await.unwrap();
        let sql = format!("LOCK TABLE {}_did IN ACCESS EXCLUSIVE MODE", cx.prefix);
        sqlx::query(AssertSqlSafe(sql))
            .execute(&mut *tx)
            .await
            .unwrap();
        if TRIES.fetch_add(1, Ordering::SeqCst) == 0 {
            sqlx::query("SELECT pg_sleep(60)")
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        note(&mut tx, &cx, "slow").await?;
        sqlx::query("SET LOCAL application_name = 'x'")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("SELECT set_config('application_name', '', false)")
            .execute(&mut *tx)
            .await
            .unwrap();
        Ok(value)
    }
    async fn panics(cx: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        note(&mut tx, &cx, "panics").await?;
        assert!(PANICS.fetch_add(1, Ordering::SeqCst) > 0, "the first time");
        Ok(value)
    }
    /// The runner does not get the transaction back.
    async fn keeps(cx: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        note(&mut tx, &cx, "keeps").await?;
        if KEEPS.fetch_add(1, Ordering::SeqCst) == 0 {
            tokio::spawn(async move {
                sleep(Duration::from_secs(2)).await;
                drop(tx);
            });
        }
        Ok(value + 1)
    }
    let place = Arc::new(place(4).await);
    let twice = Retry::attempts(2);
    let workflow = Start::new("w")
        .step_tx("slow", slow)
        .timeout(Duration::from_secs(1))
        .retry(twice)
        .step_tx("panics", panics)
        .retry(twice)
        .step_tx("keeps", keeps)
        .retry(twice)
        .build();
    let since = Instant::now();
    assert_eq!(outcome(&place, &workflow).await, DONE);
    assert!(
        since.elapsed() < Duration::from_secs(8),
        "{:?}",
        since.elapsed()
    );
    let did: Vec<String> = sqlx::query_scalar(AssertSqlSafe(format!(
        "SELECT step FROM {}_did ORDER BY step",
        place.prefix
    )))
    .fetch_all(&place.pool)
    .await
    .unwrap();
    assert_eq!(did, ["keeps", "panics", "slow"]);
    let left: i64 = place
        .ask("SELECT count(*) FROM pg_stat_activity WHERE application_name = 'left behind'")
        .await;
    assert_eq!(left, 0);
    // The pool has all of its connections again.
    let mut all = Vec::new();
    for _ in 0..4 {
        all.push(
            timeout(Duration::from_secs(5), place.pool.acquire())
                .await
                .unwrap()
                .unwrap(),
        );
    }
    drop(all);
    #[cfg(feature = "http")]
    let client = Client::new(place.store.clone());
    #[cfg(feature = "http")]
    ranvier_http::Check::ready(&client).await.unwrap();
    place.pool.close().await;
    #[cfg(feature = "http")]
    assert!(ranvier_http::Check::ready(&client).await.is_err());
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_004_a_step_that_ends_its_transaction_itself() {
    async fn commits(cx: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        note(&mut tx, &cx, "commits").await?;
        sqlx::query("COMMIT").execute(&mut *tx).await.unwrap();
        Ok(value)
    }
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w")
        .step_tx("a", commits)
        .retry(Retry::attempts(5))
        .build();
    let why = "it ended its transaction itself, and what it did may be there";
    assert_eq!(outcome(&place, &workflow).await, held("a", why));
    let did: i64 = place.ask("SELECT count(*) FROM {t}_did").await;
    assert_eq!(did, 1, "it is not repeated");
    let client = Client::new(place.store.clone()).by(Caller::new("kim"));
    let offers = client.explain("e").await.unwrap().offers;
    let offers: Vec<_> = offers
        .iter()
        .map(|offer| (offer.action, offer.needs_approval))
        .collect();
    let all = ["happened", "did_not_happen", "run_again", "close"];
    assert_eq!(offers, all.map(|action| (action, true)));
    drop(client);
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_004_an_undo_that_ends_its_transaction_itself() {
    async fn commits(cx: Cx<Arc<Place>>, mut tx: Tx, _: u32, _: u32) -> Result<(), Failure> {
        note(&mut tx, &cx, "undo").await?;
        sqlx::query("COMMIT").execute(&mut *tx).await.unwrap();
        Ok(())
    }
    async fn add(_: Cx<Arc<Place>>, value: u32) -> Result<u32, Failure> {
        Ok(value + 1)
    }
    async fn refuse(_: Cx<Arc<Place>>, _: u32) -> Result<u32, Failure> {
        Err(Failure::refused("no"))
    }
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w")
        .step("a", add)
        .undo_tx(commits)
        .step("b", refuse)
        .build();
    let why = "it ended its transaction itself, and what it did may be there";
    assert_eq!(outcome(&place, &workflow).await, held("a", why));
    let did: i64 = place.ask("SELECT count(*) FROM {t}_did").await;
    assert_eq!(did, 1, "it is not repeated");
    let client = Client::new(place.store.clone()).by(Caller::new("kim"));
    let offers = client.explain("e").await.unwrap().offers;
    let offers: Vec<_> = offers
        .iter()
        .map(|offer| (offer.action, offer.undo, offer.needs_approval))
        .collect();
    let expected = [
        ("happened", true, true),
        ("did_not_happen", true, true),
        ("run_again", true, true),
        ("close", false, true),
    ];
    assert_eq!(offers, expected);
    drop(client);
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_004_whatever_the_step_does_after_it() {
    async fn step(cx: Cx<Arc<Place>>, mut tx: Tx, how: u32) -> Result<u32, Failure> {
        note(&mut tx, &cx, &how.to_string()).await?;
        let then = match how {
            // The journal cannot be written in this one.
            0 => "COMMIT; BEGIN READ ONLY",
            1..=4 => "COMMIT",
            5 => "COMMIT; BEGIN",
            _ => "SELECT 1",
        };
        sqlx::raw_sql(then).execute(&mut *tx).await.unwrap();
        if how == 5 || how == 7 {
            _ = sqlx::query("SELECT 1 / 0").execute(&mut *tx).await;
        }
        match how {
            0 | 5 => Ok(how),
            1 => Err(Failure::temporary("later")),
            2 => Err(Failure::refused("no")),
            3 => panic!("it is there already"),
            4 => {
                std::mem::forget(tx);
                Ok(how)
            }
            _ => Err(Failure::refused("no")),
        }
    }
    let place = Arc::new(place(8).await);
    let workflow = Start::new("w")
        .step_tx("a", step)
        .retry(Retry::attempts(5))
        .build();
    let running = run(&place.store, &place, &workflow);
    let client = Client::new(place.store.clone());
    for how in 0..8 {
        let id = how.to_string();
        client.start(&workflow, &id, &how).await.unwrap();
        let waits = timeout(Duration::from_secs(5), client.wait(&workflow, &id));
        let outcome = waits.await.expect("it takes too long").unwrap();
        let count = format!("SELECT count(*) FROM {{t}}_did WHERE step = '{how}'");
        let did: i64 = place.ask(&count).await;
        if how < 6 {
            let why = "it ended its transaction itself, and what it did may be there";
            assert_eq!(outcome, held("a", why), "{how}");
            assert_eq!(did, 1, "{how}: it is not repeated");
        } else {
            assert!(matches!(outcome, Outcome::Ended(End::Failed { .. })));
            assert_eq!(did, 0, "{how}: it was rolled back");
        }
    }
    running.stop.send(()).unwrap();
    running.task.await.unwrap().unwrap();
    drop(client);
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_003_when_all_connections_are_lent() {
    static TRIES: AtomicU32 = AtomicU32::new(0);
    /// Leaves a lock that no rollback takes away.
    async fn step(_: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        let lock = "SELECT pg_advisory_lock(424242, pg_backend_pid())";
        sqlx::query(lock).execute(&mut *tx).await.unwrap();
        sleep(Duration::from_millis(100)).await;
        assert!(
            TRIES.fetch_add(1, Ordering::SeqCst) > 1,
            "both the first time"
        );
        Ok(value)
    }
    let place = Arc::new(place(2).await);
    let lane = |name| {
        let lane = Start::new(name).step_tx("s", step);
        lane.retry(Retry::attempts(2)).build()
    };
    let workflow = Start::new("w")
        .all("l", (lane("x"), lane("y")))
        .step("sum", async |_, (x, y): (u32, u32)| Ok(x + y))
        .build();
    let since = Instant::now();
    assert_eq!(outcome(&place, &workflow).await, DONE);
    assert!(
        since.elapsed() < Duration::from_secs(5),
        "{:?}",
        since.elapsed()
    );
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_003_a_step_that_the_process_does_not_wait_for() {
    async fn step(cx: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        note(&mut tx, &cx, "a").await?;
        let sql = format!(
            "LOCK TABLE {}_did IN ACCESS EXCLUSIVE MODE; SELECT pg_sleep(60)",
            cx.prefix
        );
        sqlx::raw_sql(AssertSqlSafe(sql))
            .execute(&mut *tx)
            .await
            .unwrap();
        Ok(value)
    }
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w").step_tx("a", step).build();
    let client = Client::new(place.store.clone());
    let flows = Flows::new().with(workflow.clone());
    let runner = Runner::new(&client, place.clone(), flows).grace(Duration::from_millis(100));
    client.start(&workflow, "e", &1).await.unwrap();
    let stop = sleep(Duration::from_secs(1));
    runner.run(stop).await.unwrap();
    let count = place.ask::<i64>("SELECT count(*) FROM {t}_did");
    let count = timeout(Duration::from_secs(5), count).await;
    assert_eq!(count.expect("its statement goes on"), 0);
    drop(client);
    // What was aborted lets go of it at the next occasion.
    while Arc::strong_count(&place) > 1 {
        sleep(Duration::from_millis(5)).await;
    }
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_007_the_write_of_a_result_has_its_own_time() {
    static TRIES: AtomicU32 = AtomicU32::new(0);
    async fn step(_: Cx<Arc<Place>>, _: Tx, value: u32) -> Result<u32, Failure> {
        TRIES.fetch_add(1, Ordering::SeqCst);
        sleep(Duration::from_millis(100)).await;
        Ok(value + 1)
    }
    let place = Arc::new(place(4).await);
    let limit = Duration::from_millis(300);
    let workflow = Start::new("w").step_tx("a", step).timeout(limit).build();
    let running = run(&place.store, &place, &workflow);
    let client = Client::new(place.store.clone());
    client.start(&workflow, "e", &1).await.unwrap();
    while TRIES.load(Ordering::SeqCst) == 0 {
        sleep(Duration::from_millis(5)).await;
    }
    let mut other = place.pool.begin().await.unwrap();
    let lock = format!("SELECT id FROM {}_execution FOR UPDATE", place.prefix);
    let lock = sqlx::query(AssertSqlSafe(lock));
    lock.execute(&mut *other).await.unwrap();
    sleep(3 * limit).await;
    other.rollback().await.unwrap();
    assert_eq!(client.wait(&workflow, "e").await.unwrap(), DONE);
    assert_eq!(TRIES.load(Ordering::SeqCst), 1);
    running.stop.send(()).unwrap();
    running.task.await.unwrap().unwrap();
    drop(client);
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn run_009_a_record_that_only_another_version_knows() {
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w").build();
    let client = Client::new(place.store.clone());
    client.start(&workflow, "e", &1).await.unwrap();
    let new = "INSERT INTO {t}_record
        SELECT execution, seq + 1, append, at, 'new', body FROM {t}_record";
    place.run(new).await;
    client.start(&workflow, "f", &1).await.unwrap();
    let running = run(&place.store, &place, &workflow);
    let waits = timeout(Duration::from_secs(4), client.wait(&workflow, "f"));
    waits.await.expect("it is behind the other one").unwrap();
    let row = "SELECT state || ' ' || (reason LIKE '%cannot be read%') FROM {t}_execution
        WHERE id = 'e'";
    assert_eq!(place.ask::<String>(row).await, "held true");
    // It is there for people, and they can end it.
    let history = client.history("e").await.unwrap();
    let kinds: Vec<_> = history.iter().map(|event| event.what.as_str()).collect();
    assert_eq!(kinds, ["started", "unread"]);
    let seen = client.explain("e").await.unwrap();
    assert!(seen.unread.is_some());
    let close = Action::Close;
    let (kim, lee) = (Caller::new("kim"), Caller::new("lee"));
    let (kim, lee) = (client.by(kim), client.by(lee));
    let revision = seen.summary.revision;
    let proposed = kim.act("e", revision, close.clone(), "gone").await;
    let revision = revision + 1;
    assert_eq!(proposed, Ok(Acted::Proposed { revision }));
    let proposal = client.explain("e").await.unwrap().proposal.unwrap();
    assert_eq!(proposal.action, close);
    let closed = lee.act("e", revision, Action::Approve, "").await;
    let revision = revision + 1;
    assert_eq!(closed, Ok(Acted::Applied { revision }));
    let row = "SELECT concat_ws(' ', state, reason, ended_at IS NOT NULL, wake_at, runner)
        FROM {t}_execution WHERE id = 'e'";
    assert_eq!(place.ask::<String>(row).await, "closed gone t");
    running.stop.send(()).unwrap();
    running.task.await.unwrap().unwrap();
    drop(client);
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_005_what_a_step_may_do_with_its_transaction() {
    use sqlx::Connection;
    async fn step(cx: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        // A part that is given up, and one that is not.
        let mut part = tx.begin().await.map_err(Failure::database)?;
        let sql = format!("INSERT INTO {}_did (step) VALUES ('given up')", cx.prefix);
        sqlx::query(AssertSqlSafe(sql))
            .execute(&mut *part)
            .await
            .unwrap();
        part.rollback().await.map_err(Failure::database)?;
        note(&mut tx, &cx, "kept").await?;
        // The journal is found where it was, whatever the step looks at.
        let sql = "SET LOCAL search_path TO nowhere; SET LOCAL timezone TO 'Asia/Seoul'; \
             SET LOCAL datestyle TO 'German'; SELECT 1";
        sqlx::raw_sql(sql).execute(&mut *tx).await.unwrap();
        Ok(value + 1)
    }
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w").step_tx("a", step).build();
    assert_eq!(outcome(&place, &workflow).await, DONE);
    let did: String = place.ask("SELECT string_agg(step, ',') FROM {t}_did").await;
    assert_eq!(did, "kept");
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_006_a_commit_that_the_database_refuses() {
    static TRIES: AtomicU32 = AtomicU32::new(0);
    async fn twice(cx: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        note(&mut tx, &cx, "same").await?;
        note(&mut tx, &cx, "same").await?;
        Ok(value)
    }
    /// Does not look at the error.
    async fn ignores(_: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        _ = sqlx::query("SELECT 1 / 0").execute(&mut *tx).await;
        Ok(value)
    }
    async fn conflict(_: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        if TRIES.fetch_add(1, Ordering::SeqCst) < 2 {
            let sql = "DO $$ BEGIN RAISE serialization_failure; END $$";
            sqlx::raw_sql(sql)
                .execute(&mut *tx)
                .await
                .map_err(Failure::database)?;
        }
        Ok(value + 1)
    }
    for (name, workflow, expected) in [
        (
            "unique",
            Start::new("w").step_tx("a", twice).build(),
            held("a", "its transaction was rolled back (23505)"),
        ),
        (
            "ignores",
            Start::new("w").step_tx("a", ignores).build(),
            held("a", "its transaction was rolled back (25P02)"),
        ),
        (
            "conflict",
            Start::new("w")
                .step_tx("a", conflict)
                .retry(Retry::attempts(3))
                .build(),
            DONE,
        ),
    ] {
        let place = Arc::new(place(4).await);
        place
            .run("ALTER TABLE {t}_did ADD UNIQUE (step) DEFERRABLE INITIALLY DEFERRED")
            .await;
        assert_eq!(outcome(&place, &workflow).await, expected, "{name}");
        let did: i64 = place.ask("SELECT count(*) FROM {t}_did").await;
        assert_eq!(did, 0, "{name}");
        ends(place).await;
    }
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_007_a_lost_connection_is_nobodys_fault() {
    static TRIES: AtomicU32 = AtomicU32::new(0);
    /// The server ends the connection, once while the step looks and once
    /// while it does not.
    async fn step(cx: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        note(&mut tx, &cx, "a").await?;
        let looks = TRIES.fetch_add(1, Ordering::SeqCst);
        if looks < 2 {
            let me: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
                .fetch_one(&mut *tx)
                .await
                .map_err(Failure::database)?;
            let end = sqlx::query("SELECT pg_terminate_backend($1)").bind(me);
            end.execute(&cx.pool).await.unwrap();
            sleep(Duration::from_millis(50)).await;
        }
        if looks == 0 {
            note(&mut tx, &cx, "b").await?;
        }
        Ok(value + 1)
    }
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w").step_tx("a", step).build();
    assert_eq!(outcome(&place, &workflow).await, DONE);
    assert_eq!(TRIES.load(Ordering::SeqCst), 3);
    let did: i64 = place.ask("SELECT count(*) FROM {t}_did").await;
    assert_eq!(did, 1);
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_008_a_request_in_the_last_moment_costs_no_attempt() {
    static TRIES: AtomicU32 = AtomicU32::new(0);
    /// Somebody writes to the journal between the step and its commit.
    async fn step(cx: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        TRIES.fetch_add(1, Ordering::SeqCst);
        note(&mut tx, &cx, "a").await?;
        // Another store: this runner has not heard of it yet.
        let other = PgStore::open(cx.pool.clone(), &cx.prefix).await.unwrap();
        let client = Client::new(other);
        client.pause("e").await.unwrap();
        client.resume("e").await.unwrap();
        Ok(value + 1)
    }
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w").step_tx("a", step).build();
    assert_eq!(outcome(&place, &workflow).await, DONE);
    assert_eq!(TRIES.load(Ordering::SeqCst), 1);
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_009_locks_do_not_outlive_a_silent_process() {
    let place = place(6).await;
    place.run("INSERT INTO {t}_did (step) VALUES ('row')").await;
    // A step of a process that says nothing any more.
    let limit = Duration::from_millis(500);
    let (mut tx, lent) = lent::lend(&place.pool, &place.store.shared.own, limit)
        .await
        .unwrap();
    let sql = format!("UPDATE {}_did SET value = 1", place.prefix);
    sqlx::query(AssertSqlSafe(sql))
        .execute(&mut *tx)
        .await
        .unwrap();
    let since = Instant::now();
    place.run("UPDATE {t}_did SET value = 2").await;
    let waited = since.elapsed();
    assert!(waited > limit / 2 && waited < 4 * limit, "{waited:?}");
    drop(tx);
    drop(lent);

    // A runner that took an execution and says nothing any more.
    let workflow = Plain::new("w").build();
    let slow = place.store.clone().timeout(limit);
    Client::new(place.store.clone())
        .start(&workflow, "e", &1)
        .await
        .unwrap();
    let plans = [workflow.plan.clone()];
    let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
    let long = Duration::from_secs(30);
    slow.register(first, "first", &plans, &[]).await.unwrap();
    slow.register(second, "second", &plans, &[]).await.unwrap();
    let held = slow.claim(first, long, &[]).await.unwrap();
    assert!(held.is_some());
    assert!(slow.claim(second, long, &[]).await.unwrap().is_none());
    sleep(2 * limit).await;
    assert!(slow.claim(second, long, &[]).await.unwrap().is_some());
    drop(held);

    // A commit that never comes holds the row for the time limit of the store:
    // what is set when the commit runs is seen by a deferred trigger.
    place
        .run(
            "CREATE TABLE {t}_seen (value text);
            CREATE FUNCTION {t}_look() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
              INSERT INTO {t}_seen VALUES (current_setting('idle_in_transaction_session_timeout'));
              RETURN NULL; END $$;
            CREATE CONSTRAINT TRIGGER look AFTER INSERT ON {t}_did DEFERRABLE INITIALLY DEFERRED
              FOR EACH ROW EXECUTE FUNCTION {t}_look()",
        )
        .await;
    let place = Arc::new(place);
    async fn step(cx: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        note(&mut tx, &cx, "a").await?;
        Ok(value + 1)
    }
    let workflow = Start::new("s").step_tx("a", step).build();
    let client = Client::new(place.store.clone());
    client.start(&workflow, "s", &1).await.unwrap();
    let running = run(&place.store, &place, &workflow);
    client.wait(&workflow, "s").await.unwrap();
    running.stop.send(()).unwrap();
    running.task.await.unwrap().unwrap();
    let seen: String = place.ask("SELECT value FROM {t}_seen").await;
    assert_eq!(seen, "10s");
    place
        .run("DROP TABLE {t}_seen; DROP FUNCTION {t}_look CASCADE")
        .await;
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_013_a_request_is_heard_between_two_rounds() {
    async fn rounds(
        cx: Cx<Arc<Place>>,
        mut tx: Tx,
        value: u32,
        at: Option<u32>,
    ) -> Result<Round<u32, u32>, Failure> {
        note(&mut tx, &cx, "round").await?;
        sleep(Duration::from_millis(20)).await;
        Ok(match at.unwrap_or(0) {
            200 => Round::Done(value + 1),
            at => Round::More(at + 1),
        })
    }
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w").repeat_tx("a", rounds).build();
    let first = run(&place.store, &place, &workflow);
    let client = Client::new(place.store.clone());
    client.start(&workflow, "e", &1).await.unwrap();
    let count = "SELECT count(*) FROM {t}_did";
    let some = async |least: i64| {
        while place.ask::<i64>(count).await < least {
            sleep(Duration::from_millis(5)).await;
        }
    };
    timeout(Duration::from_secs(10), some(5)).await.unwrap();
    client.pause("e").await.unwrap();
    assert_eq!(client.wait(&workflow, "e").await, Ok(Outcome::Paused));
    let paused = place.ask::<i64>(count).await;
    assert!(paused < 100, "{paused}");
    // The row knows how far it came.
    let position = "SELECT (position->'a'->>'count')::int8 FROM {t}_execution";
    assert_eq!(place.ask::<i64>(position).await, paused);
    let steps = client.explain("e").await.unwrap().steps;
    assert_eq!(steps[0].state, "partial");

    client.resume("e").await.unwrap();
    timeout(Duration::from_secs(10), some(paused + 5))
        .await
        .unwrap();
    first.stop.send(()).unwrap();
    first.task.await.unwrap().unwrap();
    let stopped = place.ask::<i64>(count).await;
    assert!(stopped < 150, "{stopped}");
    let owner = "SELECT runner IS NULL FROM {t}_execution";
    assert!(place.ask::<bool>(owner).await);

    let second = run(&place.store, &place, &workflow);
    let ends = client.wait(&workflow, "e");
    let outcome = timeout(Duration::from_secs(20), ends).await.unwrap();
    assert_eq!(outcome, Ok(DONE));
    assert_eq!(place.ask::<i64>(count).await, 201, "no round is repeated");
    let kinds = "SELECT string_agg(kind, ' ' ORDER BY seq) FROM {t}_record";
    assert_eq!(
        place.ask::<String>(kinds).await,
        "started began requested interrupted requested began interrupted began succeeded ended",
        "a round is not a record"
    );
    second.stop.send(()).unwrap();
    second.task.await.unwrap().unwrap();
    self::ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_010_a_small_pool_is_enough() {
    async fn step(cx: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        note(&mut tx, &cx, "a").await?;
        sleep(Duration::from_millis(5)).await;
        Ok(value + 1)
    }
    let place = Arc::new(place(2).await);
    let workflow = Start::new("w")
        .step_tx("a", step)
        .step_tx("b", step)
        .build();
    let client = Client::new(place.store.clone());
    let running = run(&place.store, &place, &workflow);
    let ids: Vec<_> = (0..40).map(|number| format!("e{number}")).collect();
    for id in &ids {
        client.start(&workflow, id, &0).await.unwrap();
    }
    for id in &ids {
        let waits = client.wait(&workflow, id);
        let outcome = timeout(Duration::from_secs(20), waits).await.unwrap();
        assert_eq!(outcome, Ok(DONE));
    }
    let did: i64 = place.ask("SELECT count(*) FROM {t}_did").await;
    assert_eq!(did, 80);
    // The application has them all, and the runner is still seen.
    let ours = [
        place.pool.acquire().await.unwrap(),
        place.pool.acquire().await.unwrap(),
    ];
    let beat = place.store.beat(Uuid::new_v4());
    let beat = timeout(Duration::from_secs(5), beat).await.unwrap();
    assert!(beat.unwrap().is_none(), "nobody has registered this one");
    drop(ours);
    running.stop.send(()).unwrap();
    running.task.await.unwrap().unwrap();
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_011_processes_hear_of_each_other() {
    async fn listens(cx: Cx<Arc<Place>>, _: u32) -> Result<u32, Failure> {
        cx.stop_requested().await;
        Err(Failure::Interrupted)
    }
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w").step("a", listens).build();
    let running = run(&place.store, &place, &workflow);
    // It listens by now, and has looked for the first time.
    sleep(Duration::from_secs(1)).await;
    let other = PgStore::open(place.pool.clone(), &place.prefix)
        .await
        .unwrap();
    let client = Client::new(other);
    let since = Instant::now();
    client.start(&workflow, "e", &1).await.unwrap();
    let begun = async {
        while place.ask::<String>("SELECT state FROM {t}_execution").await != "running" {
            sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(Duration::from_secs(10), begun).await.unwrap();
    client.cancel("e").await.unwrap();
    client.wait(&workflow, "e").await.unwrap();
    assert!(
        since.elapsed() < Duration::from_secs(2),
        "{:?}",
        since.elapsed()
    );
    running.stop.send(()).unwrap();
    running.task.await.unwrap().unwrap();
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_011_a_runner_that_stops_hands_over() {
    static TRIES: AtomicU32 = AtomicU32::new(0);
    async fn listens(cx: Cx<Arc<Place>>, value: u32) -> Result<u32, Failure> {
        if TRIES.fetch_add(1, Ordering::SeqCst) > 0 {
            return Ok(value + 1);
        }
        cx.stop_requested().await;
        Err(Failure::Interrupted)
    }
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w").step("a", listens).build();
    let first = run(&place.store, &place, &workflow);
    let client = Client::new(place.store.clone());
    client.start(&workflow, "e", &1).await.unwrap();
    let begun = async {
        while TRIES.load(Ordering::SeqCst) == 0 {
            sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(Duration::from_secs(10), begun).await.unwrap();
    let other = PgStore::open(place.pool.clone(), &place.prefix)
        .await
        .unwrap();
    let second = run(&other, &place, &workflow);
    // It listens by now, and has looked for the first time.
    sleep(Duration::from_secs(1)).await;
    let since = Instant::now();
    first.stop.send(()).unwrap();
    first.task.await.unwrap().unwrap();
    assert_eq!(client.wait(&workflow, "e").await, Ok(DONE));
    assert!(
        since.elapsed() < Duration::from_secs(2),
        "{:?}",
        since.elapsed()
    );
    second.stop.send(()).unwrap();
    second.task.await.unwrap().unwrap();
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_012_the_row_of_an_execution() {
    async fn refuses(_: Cx<Arc<Place>>, _: u32) -> Result<u32, Failure> {
        Err(Failure::unknown("who \0 knows"))
    }
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w").step("a", refuses).build();
    let running = run(&place.store, &place, &workflow);
    let mut kim = Caller::new("kim");
    kim.tenant = Some("t1".into());
    let client = Client::new(place.store.clone()).by(kim);
    client.start(&workflow, "e", &1).await.unwrap();
    client.wait(&workflow, "e").await.unwrap();
    let row = "SELECT concat_ws(' ', workflow, state, step, tenant, caller->>'subject',
        ended_at IS NULL, late, revision) FROM {t}_execution";
    let row: String = place.ask(row).await;
    assert_eq!(row, "w held a t1 kim t f 3");
    client.cancel("e").await.unwrap();
    let kinds = "SELECT string_agg(kind, ' ' ORDER BY seq) FROM {t}_record";
    let kinds: String = place.ask(kinds).await;
    assert_eq!(kinds, "started began unknown requested");
    running.stop.send(()).unwrap();
    running.task.await.unwrap().unwrap();
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_014_transactions_that_end_together() {
    fn lane(name: &'static str, pause: u64) -> Workflow {
        let step = move |cx: Cx<Arc<Place>>, mut tx: Tx, value: u32| async move {
            note(&mut tx, &cx, name).await?;
            if pause == 0 {
                // The write of this one takes longer than the other lanes do.
                let row = format!("SELECT FROM {}_execution FOR UPDATE", cx.prefix);
                let mut other = cx.pool.begin().await.unwrap();
                sqlx::query(AssertSqlSafe(row))
                    .execute(&mut *other)
                    .await
                    .unwrap();
                tokio::spawn(async move {
                    sleep(Duration::from_millis(500)).await;
                    other.rollback().await.unwrap();
                });
            }
            sleep(Duration::from_millis(pause)).await;
            Ok(value)
        };
        Start::new(name).step_tx("s", step).build()
    }
    let place = Arc::new(place(8).await);
    let lanes = (lane("x", 0), lane("y", 100), lane("z", 100));
    let workflow = Start::new("w")
        .all("l", lanes)
        .step("sum", async |_, (x, y, z)| Ok(x + y + z - 1))
        .build();
    assert_eq!(outcome(&place, &workflow).await, DONE);
    let did: i64 = place.ask("SELECT count(*) FROM {t}_did").await;
    assert_eq!(did, 3);
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_015_the_limits_of_a_store() {
    let place = place(4).await;
    let workflow = Plain::new("w").build();
    let limit = Duration::from_millis(200);
    let slow = Client::new(place.store.clone().timeout(limit));
    slow.start(&workflow, "e", &1).await.unwrap();
    let mut other = place.pool.begin().await.unwrap();
    let row = format!("SELECT FROM {}_execution FOR UPDATE", place.prefix);
    sqlx::query(AssertSqlSafe(row))
        .execute(&mut *other)
        .await
        .unwrap();
    let since = Instant::now();
    assert_eq!(slow.cancel("e").await, Err(StoreError::Unavailable.into()));
    let waited = since.elapsed();
    assert!(waited >= limit && waited < 10 * limit, "{waited:?}");
    other.rollback().await.unwrap();

    let small = Client::new(place.store.clone().value_limit(3));
    small.start(&workflow, "small", &123).await.unwrap();
    let large = small.start(&workflow, "large", &1234).await;
    assert_eq!(large, Err(crate::StartError::TooLarge));
    place.clean_up().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_016_a_transaction_that_comes_too_late() {
    static TRIES: AtomicU32 = AtomicU32::new(0);
    static GOES_ON: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(0);
    async fn step(cx: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        note(&mut tx, &cx, "a").await?;
        if TRIES.fetch_add(1, Ordering::SeqCst) == 0 {
            GOES_ON.acquire().await.unwrap().forget();
        }
        Ok(value + 1)
    }
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w").step_tx("a", step).build();
    let first = run(&place.store, &place, &workflow);
    let client = Client::new(place.store.clone());
    client.start(&workflow, "e", &1).await.unwrap();
    while TRIES.load(Ordering::SeqCst) == 0 {
        sleep(Duration::from_millis(10)).await;
    }
    let owner: Uuid = place.ask("SELECT runner FROM {t}_execution").await;
    // It is taken for dead, until its next sign of life, which may be at once.
    let second = run(&place.store, &place, &workflow);
    while TRIES.load(Ordering::SeqCst) == 1 {
        place.store.leave(owner).await.unwrap();
        sleep(Duration::from_millis(10)).await;
    }
    let ended = timeout(Duration::from_secs(10), client.wait(&workflow, "e")).await;
    assert_eq!(ended, Ok(Ok(DONE)));
    GOES_ON.add_permits(1);
    first.stop.send(()).unwrap();
    first.task.await.unwrap().unwrap();
    let did: i64 = place.ask("SELECT count(*) FROM {t}_did").await;
    assert_eq!((did, TRIES.load(Ordering::SeqCst)), (1, 2));
    second.stop.send(()).unwrap();
    second.task.await.unwrap().unwrap();
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_010_a_store_that_is_dropped_listens_no_more() {
    let place = place(4).await;
    let store = PgStore::open(place.pool.clone(), &place.prefix);
    let store = store.await.unwrap();
    let ask = format!(
        "SELECT count(*) FROM pg_stat_activity WHERE query LIKE 'LISTEN %{}%'",
        store.shared.channel
    );
    let becomes = async |count: i64| {
        while place.ask::<i64>(&ask).await != count {
            sleep(Duration::from_millis(10)).await;
        }
    };
    let limit = Duration::from_secs(5);
    let changes = store.changes();
    timeout(limit, becomes(1)).await.unwrap();
    drop(store);
    timeout(limit, becomes(0)).await.unwrap();
    drop(changes);
    place.clean_up().await;
}

#[test]
fn pgs_007_what_the_server_says_at_the_end_of_a_connection() {
    let farewells = ["57P01", "57P05", "08006", "25P03", "25P04"];
    assert!(farewells.into_iter().all(is_farewell));
    let others = ["57014", "23505", "25P02", "40001", "25001"];
    assert!(!others.into_iter().any(is_farewell));
    assert!(["40001", "40P01", "55P03"].into_iter().all(is_conflict));
    assert!(!["23505", "55000", "57014"].into_iter().any(is_conflict));
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_011_what_processes_hear() {
    let place = place(4).await;
    let other = PgStore::open(place.pool.clone(), &place.prefix);
    let other = other.await.unwrap();
    let mut changes = other.changes();
    assert!(matches!(changes.recv().await, Ok(Changed::Anything)));
    let workflow = Begun::new("w").build();
    let client = Client::new(place.store.clone());
    client.start(&workflow, "e", &1).await.unwrap();
    client.pause("e").await.unwrap();
    for expected in [1, 2] {
        let limit = Duration::from_secs(5);
        let heard = timeout(limit, changes.recv()).await.unwrap().unwrap();
        let Changed::One {
            id,
            revision,
            calls,
        } = heard
        else {
            panic!("{heard:?}");
        };
        assert_eq!((&*id, revision, calls), ("e", expected, Call::Runners));
    }
    let heard = heard_of("7 waiters a b");
    let Some(Changed::One { id, calls, .. }) = heard else {
        panic!("{heard:?}");
    };
    assert_eq!((&*id, calls), ("a b", Call::Waiters));
    place.clean_up().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_017_a_start_in_a_transaction_of_the_application() {
    async fn add(_: Cx<Arc<Place>>, value: u32) -> Result<u32, Failure> {
        Ok(value + 1)
    }
    // One connection: nothing in a transaction may wait for a second one.
    let place = Arc::new(place(1).await);
    let workflow = Start::new("w").step("a", add).build();
    let client = Client::new(place.store.clone());
    let begin = async || place.pool.begin().await.unwrap();

    let mut tx = begin().await;
    client.start_in(&mut tx, &workflow, "e", &1).await.unwrap();
    client.start_in(&mut tx, &workflow, "e", &1).await.unwrap();
    let differs = client.start_in(&mut tx, &workflow, "e", &2).await;
    assert_eq!(differs, Err(StartError::InputDiffers));
    note(&mut tx, &place, "with it").await.unwrap();
    tx.rollback().await.unwrap();
    let gone = client.wait(&workflow, "e").await;
    assert_eq!(gone, Err(StoreError::NotFound));

    let running = run(&place.store, &place, &workflow);
    sleep(Duration::from_secs(1)).await;
    let since = Instant::now();
    let mut tx = begin().await;
    client.start_in(&mut tx, &workflow, "e", &1).await.unwrap();
    note(&mut tx, &place, "with it").await.unwrap();
    tx.commit().await.unwrap();
    client.wake("e").await;
    assert_eq!(client.wait(&workflow, "e").await, Ok(DONE));
    assert!(since.elapsed() < Duration::from_secs(2));
    // Nobody tells of this one.
    let mut tx = begin().await;
    client.start_in(&mut tx, &workflow, "f", &1).await.unwrap();
    client.start_in(&mut tx, &workflow, "e", &1).await.unwrap();
    tx.commit().await.unwrap();
    let found = timeout(Duration::from_secs(7), client.wait(&workflow, "f"));
    assert_eq!(found.await, Ok(Ok(DONE)));
    let did: i64 = place.ask("SELECT count(*) FROM {t}_did").await;
    assert_eq!(did, 1);
    running.stop.send(()).unwrap();
    running.task.await.unwrap().unwrap();
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_017_a_step_starts_another_execution() {
    static TRIES: AtomicU32 = AtomicU32::new(0);
    fn other() -> Workflow {
        async fn add(_: Cx<Arc<Place>>, value: u32) -> Result<u32, Failure> {
            Ok(value + 1)
        }
        Start::new("other").step("a", add).build()
    }
    async fn starts(cx: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        let client = Client::new(cx.store.clone());
        let id = format!("other-{}", TRIES.fetch_add(1, Ordering::SeqCst));
        let started = client.start_in(&mut tx, &other(), &id, &1).await;
        started.map_err(|error| Failure::temporary(error.to_string()))?;
        if id == "other-0" {
            return Err(Failure::temporary("once more"));
        }
        Ok(value + 1)
    }
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w")
        .step_tx("a", starts)
        .retry(Retry::attempts(2))
        .build();
    assert_eq!(outcome(&place, &workflow).await, DONE);
    let started: Vec<String> = place
        .ask("SELECT array_agg(id ORDER BY id)::text[] FROM {t}_execution")
        .await;
    assert_eq!(started, ["e", "other-1"]);
    ends(place).await;
}

/// A runner for a parent and what it starts.
fn run_both(store: &PgStore, place: &Arc<Place>, flows: [&Workflow; 2]) -> Running {
    let (stop, stopped) = oneshot::channel();
    let flows = flows.into_iter().cloned().fold(Flows::new(), Flows::with);
    let runner = Runner::new(&Client::new(store.clone()), place.clone(), flows);
    let task = tokio::spawn(runner.run(async { _ = stopped.await }));
    Running { stop, task }
}

impl Running {
    async fn ends(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }
}

async fn list(_: Cx<Arc<Place>>, count: u32) -> Result<Vec<u32>, Failure> {
    Ok((0..count).collect())
}

async fn sum(_: Cx<Arc<Place>>, values: Vec<u32>) -> Result<u32, Failure> {
    Ok(values.iter().sum())
}

/// The parent is cancelled, and with it its children, while they end.
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_018_a_parent_and_its_children_do_not_wait_for_each_other() {
    async fn quick(_: Cx<Arc<Place>>, value: u32) -> Result<u32, Failure> {
        sleep(Duration::from_millis(u64::from(value % 7) * 3)).await;
        Ok(value)
    }
    let place = Arc::new(place(20).await);
    let deadlocks = async || -> i64 {
        // The server counts them a moment later.
        sleep(Duration::from_millis(1200)).await;
        place
            .ask("SELECT deadlocks FROM pg_stat_database WHERE datname = current_database()")
            .await
    };
    let child = Start::new("child").step("a", quick).build();
    let parent = Start::new("w")
        .step("list", list)
        .each("all", 1000, Start::new("one").child("c", &child).build())
        .step("sum", sum)
        .build();
    let before = deadlocks().await;
    let [one, two] = [(); 2].map(|()| run_both(&place.store, &place, [&parent, &child]));
    let client = Client::new(place.store.clone());
    let mut plays = JoinSet::new();
    for index in 0..40_u64 {
        let (client, parent) = (client.clone(), parent.clone());
        plays.spawn(async move {
            let id = format!("e{index}");
            client.start(&parent, &id, &10).await.unwrap();
            sleep(Duration::from_millis(index * 5)).await;
            client.cancel(&id).await.unwrap();
            let ended = timeout(Duration::from_secs(20), client.wait(&parent, &id));
            ended.await.expect("it hangs").unwrap()
        });
    }
    let ends = plays.join_all().await;
    let is_cancelled = |end: &&_| matches!(end, Outcome::Ended(End::Cancelled { .. }));
    let cancelled = ends.iter().filter(is_cancelled).count();
    assert!(cancelled > 0, "{ends:?}");
    assert_eq!(deadlocks().await, before);
    let open: i64 = place
        .ask("SELECT count(*) FROM {t}_execution WHERE ended_at IS NULL")
        .await;
    assert_eq!(open, 0, "no child is left alone");
    one.ends().await;
    two.ends().await;

    // More of them than one write starts, and nobody who runs them.
    let only = run(&place.store, &place, &parent);
    client.start(&parent, "many", &250).await.unwrap();
    let all = async {
        let begun = "SELECT count(*) FROM {t}_execution WHERE parent = 'many'";
        while place.ask::<i64>(begun).await < 250 {
            sleep(Duration::from_millis(20)).await;
        }
    };
    let since = timeout(Duration::from_secs(3), all).await;
    since.expect("the rest does not follow at once");
    only.ends().await;
    self::ends(place).await;
}

/// A signal and the end of a child are heard of in the other process.
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_011_whoever_waits_goes_on_at_once() {
    const GO: crate::Signal<u32> = crate::Signal::new("go");
    async fn add(_: Cx<Arc<Place>>, value: u32) -> Result<u32, Failure> {
        Ok(value + 1)
    }
    async fn take(
        _: Cx<Arc<Place>>,
        (value, answer): (u32, Option<crate::Answer<u32>>),
    ) -> Result<u32, Failure> {
        Ok(value + answer.map_or(0, |answer| answer.value))
    }
    let place = Arc::new(place(4).await);
    let elsewhere = PgStore::open(pool(4).await, &place.prefix).await.unwrap();
    let child = Start::new("child")
        .step("a", add)
        .wait_for(&GO, Duration::from_secs(60))
        .step("b", take)
        .build();
    let parent = Start::new("w").child("c", &child).build();
    let here = run(&place.store, &place, &parent);
    let there = run(&elsewhere, &place, &child);
    let client = Client::new(place.store.clone());
    client.start(&parent, "e", &1).await.unwrap();
    // Until the child waits as well.
    let waits = "SELECT count(*) FROM {t}_execution WHERE state = 'waiting'";
    while place.ask::<i64>(waits).await < 2 {
        sleep(Duration::from_millis(10)).await;
    }
    let awaited = client.explain("e").await.unwrap().awaited;
    let id = awaited[0].execution.clone().unwrap();
    let since = Instant::now();
    client.signal(&id, &GO, &5).await.unwrap();
    let end = timeout(Duration::from_secs(20), client.wait(&parent, "e"));
    assert_eq!(end.await.unwrap(), Ok(Outcome::Ended(End::Completed(7))));
    assert!(since.elapsed() < Duration::from_secs(1));
    let row: String = place
        .ask("SELECT parent FROM {t}_execution WHERE workflow = 'child'")
        .await;
    assert_eq!(row, "e");
    here.ends().await;
    there.ends().await;
    drop(elsewhere);
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn mod_001_a_start_in_a_transaction_is_refused() {
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w").build();
    let client = Client::new(place.store.clone());
    client.start(&workflow, "e", &1).await.unwrap();
    // Another process, which has no runner.
    let store = PgStore::open(place.pool.clone(), &place.prefix);
    let other = Client::new(store.await.unwrap());
    client.set_mode(Mode::Draining, "why").await.unwrap();
    let mode = other.mode().await.unwrap();
    assert_eq!(
        (mode.mode, mode.reason.as_deref()),
        (Mode::Draining, Some("why"))
    );
    assert_eq!(mode.by.unwrap().subject, "ranvier:system");
    let refused = Err(StartError::NotAccepting);
    assert_eq!(other.start(&workflow, "f", &1).await, refused);
    assert_eq!(other.start(&workflow, "e", &1).await, Ok(Started::Existing));
    let mut tx = place.pool.begin().await.unwrap();
    assert_eq!(other.start_in(&mut tx, &workflow, "f", &1).await, refused);
    // The transaction can still be used.
    assert_eq!(
        other.start_in(&mut tx, &workflow, "e", &1).await,
        Ok(Started::Existing)
    );
    let differs = other.start_in(&mut tx, &workflow, "e", &2).await;
    assert_eq!(differs, Err(StartError::InputDiffers));
    tx.commit().await.unwrap();
    assert_eq!(
        place.ask::<i64>("SELECT count(*) FROM {t}_execution").await,
        1
    );
    // As it is done before an application is started on a restored database.
    place.run("UPDATE {t}_format SET mode = 'stopped'").await;
    assert_eq!(other.start(&workflow, "f", &1).await, refused);
    let running = run(&place.store, &place, &workflow);
    sleep(Duration::from_millis(500)).await;
    let state = "SELECT state FROM {t}_execution";
    assert_eq!(place.ask::<String>(state).await, "ready");
    client.set_mode(Mode::Open, "it is clean").await.unwrap();
    let ended = timeout(Duration::from_secs(2), client.wait(&workflow, "e")).await;
    assert_eq!(ended, Ok(Ok(Outcome::Ended(End::Completed(1)))), "at once");
    running.stop.send(()).unwrap();
    running.task.await.unwrap().unwrap();
    drop((client, other));
    ends(place).await;
}

/// When a new mode is there, what was decided before is there as well.
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn mod_003_nothing_begins_after_the_mode_was_set() {
    let place = Arc::new(place(12).await);
    let workflow = Start::new("w").build();
    let client = Client::new(place.store.clone());
    let count = async || -> i64 { place.ask("SELECT count(*) FROM {t}_execution").await };

    // Starts that never cease, alone and in transactions of the application.
    let mut starts = JoinSet::new();
    for one in 0..8 {
        let (client, workflow, pool) = (client.clone(), workflow.clone(), place.pool.clone());
        starts.spawn(async move {
            for index in 0.. {
                let id = format!("{one}-{index}");
                let started = if one % 2 == 0 {
                    client.start(&workflow, &id, &1).await
                } else {
                    let mut tx = pool.begin().await.unwrap();
                    let started = client.start_in(&mut tx, &workflow, &id, &1).await;
                    sleep(Duration::from_millis(3)).await;
                    tx.commit().await.unwrap();
                    started
                };
                match started {
                    Ok(_) => {}
                    Err(StartError::NotAccepting) => return index,
                    Err(error) => panic!("{error:?}"),
                }
            }
            unreachable!()
        });
    }
    while count().await <= 20 {
        sleep(Duration::from_millis(20)).await;
    }
    // It does not wait until there are no more of them.
    client.set_mode(Mode::Draining, "why").await.unwrap();
    let there = count().await;
    let begun: i64 = starts.join_all().await.into_iter().sum();
    assert_eq!((count().await, begun), (there, there));
    client.set_mode(Mode::Open, "why").await.unwrap();

    // A transaction that has started one and stays open: it is waited for.
    let mut tx = place.pool.begin().await.unwrap();
    client
        .start_in(&mut tx, &workflow, "open", &1)
        .await
        .unwrap();
    let hasty = Client::new(place.store.clone().timeout(Duration::from_millis(500)));
    let busy = hasty.set_mode(Mode::Draining, "why").await;
    assert_eq!(busy, Err(crate::ActError::Busy));
    assert_eq!(client.mode().await.unwrap().mode, Mode::Open);
    client.start(&workflow, "after", &1).await.unwrap();
    let set = tokio::spawn({
        let client = client.clone();
        async move { client.set_mode(Mode::Draining, "why").await }
    });
    sleep(Duration::from_millis(200)).await;
    assert!(!set.is_finished());
    tx.commit().await.unwrap();
    set.await.unwrap().unwrap();
    assert_eq!(count().await, there + 2);
    client.set_mode(Mode::Open, "why").await.unwrap();

    // One that sees the past.
    for level in ["REPEATABLE READ", "SERIALIZABLE"] {
        let begin = format!("BEGIN ISOLATION LEVEL {level}; SELECT 1");
        let begin = async || {
            let begin = place.pool.begin_with(AssertSqlSafe(begin.clone())).await;
            let mut tx = begin.unwrap();
            // Its view of the world begins with its first statement.
            sqlx::query("SELECT 1").execute(&mut *tx).await.unwrap();
            tx
        };
        let mut tx = begin().await;
        client
            .start_in(&mut tx, &workflow, level.get(..1).unwrap(), &1)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let mut tx = begin().await;
        client.set_mode(Mode::Draining, "why").await.unwrap();
        let late = client.start_in(&mut tx, &workflow, "late", &1).await;
        assert_eq!(late, Err(StartError::Store(StoreError::Unavailable)));
        tx.rollback().await.unwrap();
        client.set_mode(Mode::Open, "why").await.unwrap();
    }
    assert_eq!(count().await, there + 4);

    // One that has read the mode, and waits for the end of a row with its id.
    let mut tx = place.pool.begin().await.unwrap();
    let gone = "DELETE FROM {t}_record WHERE execution = 'after';
        DELETE FROM {t}_execution WHERE id = 'after'";
    let gone = sqlx::raw_sql(AssertSqlSafe(gone.replace("{t}", &place.prefix)));
    gone.execute(&mut *tx).await.unwrap();
    let start = tokio::spawn({
        let (client, workflow) = (client.clone(), workflow.clone());
        async move { client.start(&workflow, "after", &1).await }
    });
    sleep(Duration::from_millis(200)).await;
    let set = tokio::spawn({
        let client = client.clone();
        async move { client.set_mode(Mode::Draining, "why").await }
    });
    sleep(Duration::from_millis(200)).await;
    assert!(!start.is_finished() && !set.is_finished());
    tx.commit().await.unwrap();
    set.await.unwrap().unwrap();
    assert_eq!(count().await, there + 4, "it is there when the mode is");
    start.await.unwrap().unwrap();
    drop((client, hasty));
    ends(place).await;
}

/// The first step is a transaction, and with its result a child begins whose
/// workflow this runner does not have. There is only one connection.
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_010_a_child_that_others_run() {
    async fn first(cx: Cx<Arc<Place>>, mut tx: Tx, value: u32) -> Result<u32, Failure> {
        note(&mut tx, &cx, "a").await?;
        Ok(value)
    }
    async fn add(_: Cx<Arc<Place>>, value: u32) -> Result<u32, Failure> {
        Ok(value + 1)
    }
    let place = Arc::new(place(1).await);
    let child = Start::new("child").step("b", add).build();
    let parent = Start::new("w").step_tx("a", first).child("c", &child);
    let parent = parent.build();
    let client = Client::new(place.store.clone());
    client.start(&parent, "e", &1).await.unwrap();
    let running = run(&place.store, &place, &parent);
    let children = "SELECT count(*) FROM {t}_execution WHERE parent = 'e'";
    let since = Instant::now();
    while place.ask::<i64>(children).await == 0 {
        assert!(since.elapsed() < Duration::from_secs(5));
        sleep(Duration::from_millis(20)).await;
    }
    running.ends().await;
    drop(client);
    ends(place).await;
}

/// The indexes serve the queries that every runner asks all the time: what has
/// ended and what waits costs nothing.
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pgs_019_what_waits_and_what_has_ended_is_not_read() {
    let place = place(2).await;
    let one = Plain::new("w").build();
    let two = Plain::new("w").sleep("s", Duration::from_secs(1)).build();
    let client = Client::new(place.store.clone());
    client.start(&one, "e", &1).await.unwrap();
    // One of ten waits, and the others have ended.
    place
        .run(
            "INSERT INTO {t}_execution (id, workflow, state, caller, started_at, updated_at,
               ended_at, revision, stands, plan, wake_at, position)
             SELECT 'x' || n, 'w', 'waiting', '{}', now(), now(),
               CASE WHEN n % 10 > 0 THEN now() END, 1, false, plan,
               CASE WHEN n % 20 > 0 THEN now() + interval '1 day' END, '{}'
             FROM {t}_execution, generate_series(1, 20000) AS n;
             DELETE FROM {t}_execution WHERE id = 'e';
             ANALYZE {t}_execution;",
        )
        .await;
    let runner = Uuid::new_v4();
    let register = async |workflow: &crate::flow::Workflow<Place, u32, u32>| {
        let plans = [workflow.plan.clone()];
        place
            .store
            .register(runner, "r", &plans, &[])
            .await
            .unwrap();
    };
    // What a query has read in vain, and how.
    let explain = async |explain: sqlx::query::QueryScalar<'_, sqlx::Postgres, String, _>| {
        let plan = explain.fetch_all(&place.pool).await.unwrap();
        let removed = |line: &String| -> Option<u64> {
            line.split_once("Removed by Filter: ")?
                .1
                .trim()
                .parse()
                .ok()
        };
        let removed: u64 = plan.iter().filter_map(removed).sum();
        (removed, plan.join("\n"))
    };
    let ask = |query: &SqlStr| {
        let explain = format!("EXPLAIN ANALYZE {}", query.as_str());
        sqlx::query_scalar::<_, String>(AssertSqlSafe(explain))
    };
    let sql = &place.store.shared.sql;
    let none = Vec::<String>::new();
    let claim = || ask(&sql.claim).bind(runner).bind(none.clone());
    let stranger = || {
        let stranger = ask(&sql.stranger).bind(runner).bind(none.clone());
        stranger.bind(30_000_i64).bind(60_000_i64)
    };
    register(&one).await;
    let mut unfinished = ask(&sql.list).bind("").bind(true);
    for _ in ["workflow", "state", "tenant", "tenant", "parent"] {
        unfinished = unfinished.bind(None::<String>);
    }
    let unfinished = unfinished.bind(None::<i64>).bind(1_000_i64);
    for query in [claim(), stranger(), unfinished] {
        let (removed, plan) = explain(query).await;
        assert!(removed < 100, "{plan}");
    }
    // Now all of them are of a definition that nobody has.
    register(&two).await;
    let (removed, plan) = explain(stranger()).await;
    assert!(removed < 3_000, "{plan}");
    drop(client);
    place.clean_up().await;
}

/// One round is committed and the next one takes its time.
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn upg_005_a_repeated_transaction_that_is_gone() {
    async fn rounds(
        _: Cx<Arc<Place>>,
        _: Tx,
        value: u32,
        round: Option<u32>,
    ) -> Result<Round<u32, u32>, Failure> {
        if round.is_none() {
            return Ok(Round::More(value));
        }
        sleep(Duration::from_secs(1)).await;
        Ok(Round::Done(value))
    }
    async fn add(_: Cx<Arc<Place>>, value: u32) -> Result<u32, Failure> {
        Ok(value + 1)
    }
    let place = Arc::new(place(6).await);
    let one = Start::new("w").repeat_tx("a", rounds).build();
    let two = Start::new("w").version("2").step("b", add);
    let two = two.upgrade(Upgrade::from("1").removed("a")).build();
    let client = Client::new(place.store.clone());
    client.start(&one, "e", &1).await.unwrap();
    let running = run(&place.store, &place, &one);
    let has_begun = async || -> bool {
        let position = "SELECT position::text LIKE '%\"a\"%' FROM {t}_execution";
        place.ask(position).await
    };
    while !has_begun().await {
        sleep(Duration::from_millis(20)).await;
    }
    let misfits = client.check(&Flows::new().with(two)).await.unwrap();
    let why = "it is done in part, and the new definition is without it";
    assert_eq!(misfits.unfit[0].to_string(), format!("w e at a: {why}"));
    running.ends().await;
    drop(client);
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn upg_001_who_takes_over_in_postgres() {
    async fn add(_: Cx<Arc<Place>>, value: u32) -> Result<u32, Failure> {
        Ok(value + 1)
    }
    let place = Arc::new(place(6).await);
    let one = Start::new("w").build();
    let two = Start::new("w").step("b", add).build();
    let other = Start::new("other").build();
    let client = Client::new(place.store.clone());
    let store = &place.store;
    let (dead, ignored) = (Duration::from_secs(30), Duration::from_secs(60));
    let ask = async |runner| {
        let stranger = store.claim_stranger(runner, dead, ignored, &[]).await;
        stranger.unwrap().map(|found| found.is_later)
    };
    let [old, new, strange] = [(); 3].map(|()| Uuid::new_v4());
    store
        .register(old, "old", std::slice::from_ref(&one.plan), &[])
        .await
        .unwrap();
    client.start(&one, "e", &1).await.unwrap();
    store
        .register(new, "new", std::slice::from_ref(&two.plan), &[])
        .await
        .unwrap();
    let others = [other.plan.clone()];
    store
        .register(strange, "strange", &others, &[])
        .await
        .unwrap();
    assert_eq!(ask(new).await, None, "the old one lives");
    let dies =
        format!("UPDATE {{t}}_runner SET seen_at = now() - interval '31 s' WHERE id = '{old}'");
    place.run(&dies).await;
    assert_eq!(ask(strange).await, None);
    assert_eq!(ask(new).await, Some(true));
    place
        .run("UPDATE {t}_execution SET wake_at = now() + interval '1 h'")
        .await;
    assert_eq!(ask(new).await, None, "there is nothing to do yet");
    // It belongs to a dead runner, or to a living one.
    let owned = |by| format!("UPDATE {{t}}_execution SET runner = '{by}'");
    place.run(&owned(old)).await;
    assert_eq!(ask(new).await, Some(true));
    place.run(&owned(strange)).await;
    assert_eq!(ask(new).await, None);
    let free = "UPDATE {t}_execution SET runner = NULL, wake_at = now()";
    place.run(free).await;
    let except = ["e".to_owned()];
    let none = store.claim_stranger(new, dead, ignored, &except).await;
    assert!(none.unwrap().is_none());

    // One that is not later says so after a minute.
    assert!(
        !store
            .is_later(&one.plan.fingerprint(), &two.plan.fingerprint())
            .await
            .unwrap()
    );
    store.prefer(&one.plan).await.unwrap();
    assert!(
        store
            .is_later(&one.plan.fingerprint(), &two.plan.fingerprint())
            .await
            .unwrap()
    );
    assert_eq!(ask(new).await, None);
    let long_ago = "UPDATE {t}_execution SET updated_at = now() - interval '61 s'";
    place.run(long_ago).await;
    assert_eq!(ask(new).await, None, "it was to go on only now");
    place
        .run("UPDATE {t}_execution SET wake_at = now() - interval '61 s'")
        .await;
    assert_eq!(ask(new).await, Some(false));
    client.set_mode(Mode::Stopped, "why").await.unwrap();
    assert_eq!(ask(new).await, None);
    client.set_mode(Mode::Open, "why").await.unwrap();

    // And all of it together.
    store.prefer(&two.plan).await.unwrap();
    store.leave(new).await.unwrap();
    let running = run(store, &place, &two);
    let ended = timeout(Duration::from_secs(5), client.wait(&two, "e")).await;
    assert_eq!(ended, Ok(Ok(DONE)));
    running.stop.send(()).unwrap();
    running.task.await.unwrap().unwrap();
    drop(client);
    ends(place).await;
}

/// The policies are not in the database. A process that has read a definition
/// there, before its runner began, has it without them.
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn rpl_001_the_policies_of_the_runner_count_in_postgres() {
    async fn fails_once(cx: Cx<Arc<Place>>, value: u32) -> Result<u32, Failure> {
        match cx.attempt() {
            1 => Err(Failure::temporary("busy")),
            _ => Ok(value + 1),
        }
    }
    let place = Arc::new(place(6).await);
    let workflow = Start::new("w")
        .step("a", fails_once)
        .retry(Retry::attempts(2))
        .build();
    Client::new(place.store.clone())
        .start(&workflow, "e", &1)
        .await
        .unwrap();
    let store = PgStore::open(place.pool.clone(), &place.prefix)
        .await
        .unwrap();
    let client = Client::new(store.clone());
    client.explain("e").await.unwrap();
    let running = run(&store, &place, &workflow);
    let ended = timeout(Duration::from_secs(5), client.wait(&workflow, "e")).await;
    assert_eq!(ended, Ok(Ok(DONE)));
    running.stop.send(()).unwrap();
    running.task.await.unwrap().unwrap();
    drop((client, store));
    ends(place).await;
}

/// Everything that is in the tables about executions, as one text.
async fn everything(place: &Place) -> String {
    let sql = "SELECT concat(
        (SELECT string_agg(e::text, ' ') FROM {t}_execution e),
        (SELECT string_agg(r::text, ' ') FROM {t}_record r))";
    place.ask::<String>(sql).await
}

#[cfg(feature = "encrypt")]
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn enc_001_no_value_is_written_as_it_is_in_postgres() {
    use crate::runner::secrets::{a_whole_execution, ring};
    let place = Arc::new(place(4).await);
    let store = place.store.clone().codec(ring("one"));
    let written = a_whole_execution(&store).await;
    assert!(!written.contains("secret"), "{written}");
    let all = everything(&place).await;
    assert!(all.contains("answer") && !all.contains("secret"), "{all}");

    // The position of a transaction that is repeated.
    async fn rounds(
        _: Cx<Arc<Place>>,
        _: Tx,
        value: u32,
        at: Option<String>,
    ) -> Result<Round<String, u32>, Failure> {
        match at.as_deref() {
            None => Ok(Round::More("the secret place".into())),
            Some("the secret place") => {
                sleep(Duration::from_millis(300)).await;
                Ok(Round::Done(value + 1))
            }
            Some(other) => panic!("{other}"),
        }
    }
    let workflow = Start::new("w").repeat_tx("a", rounds).build();
    let client = Client::new(store.clone());
    let running = run(&store, &place, &workflow);
    client.start(&workflow, "r", &1).await.unwrap();
    let positions = "SELECT position::text FROM {t}_execution WHERE id = 'r'";
    let at = loop {
        let at = place.ask::<Option<String>>(positions).await;
        if let Some(at) = at.filter(|at| at.contains("\"a\"")) {
            break at;
        }
    };
    assert!(!at.contains("secret"), "{at}");
    assert_eq!(client.wait(&workflow, "r").await, Ok(DONE));
    running.ends().await;
    drop((client, store));
    ends(place).await;
}

#[cfg(feature = "encrypt")]
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn enc_004_a_silent_key_service_keeps_no_connection() {
    use crate::runner::secrets::{Answers, Keys, ring};
    async fn add(_: Cx<Arc<Place>>, value: u32) -> Result<u32, Failure> {
        Ok(value + 1)
    }
    let place = Arc::new(place(1).await);
    let keys = Keys::new(ring("one"));
    let coded = place.store.clone().codec(keys.clone());
    let client = Client::new(coded.clone());
    let workflow = Start::new("w").step("a", add).build();
    for id in ["e", "f"] {
        client.start(&workflow, id, &1).await.unwrap();
    }
    keys.answer(Answers::Never);
    let running = run(&coded, &place, &workflow);
    // Both are waited for, and the only connection is free.
    for _ in 0..20 {
        sleep(Duration::from_millis(50)).await;
        let ask = place.ask::<i64>("SELECT count(*) FROM {t}_execution WHERE state = 'ready'");
        let ready = timeout(Duration::from_secs(1), ask).await;
        assert_eq!(ready, Ok(2));
    }
    let locked = "SELECT count(*) FROM (SELECT 1 FROM {t}_execution FOR UPDATE SKIP LOCKED) t";
    assert_eq!(place.ask::<i64>(locked).await, 2);
    // Somebody else may write meanwhile.
    let plain = Client::new(place.store.clone());
    let cancelled = timeout(Duration::from_secs(1), plain.cancel("f")).await;
    assert_eq!(cancelled, Ok(Ok(())));
    keys.answer(Answers::Well);
    let ended = timeout(Duration::from_secs(25), client.wait(&workflow, "e")).await;
    assert_eq!(ended, Ok(Ok(DONE)));
    let ended = timeout(Duration::from_secs(5), client.wait(&workflow, "f")).await;
    assert!(matches!(
        ended,
        Ok(Ok(Outcome::Ended(End::Cancelled { .. })))
    ));
    running.ends().await;
    drop((client, plain, coded));
    ends(place).await;
}

#[cfg(feature = "encrypt")]
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn enc_006_a_store_that_takes_only_what_is_encrypted_in_postgres() {
    use crate::runner::secrets::{a_store_that_wants_keys, ring};
    let place = Arc::new(place(4).await);
    let coded = place.store.clone().codec(ring("one"));
    // Another process, which has heard of nothing.
    let old = PgStore::open(place.pool.clone(), &place.prefix);
    let old = Client::new(old.await.unwrap());
    a_store_that_wants_keys(&place.store, &coded).await;

    let workflow = Start::new("w").build();
    let refused = Err(StartError::CodecRequired);
    assert_eq!(old.start(&workflow, "x", &1).await, refused);
    let mut tx = place.pool.begin().await.unwrap();
    assert_eq!(old.start_in(&mut tx, &workflow, "x", &1).await, refused);
    let coded = Client::new(coded);
    assert_eq!(
        coded.start_in(&mut tx, &workflow, "x", &1).await,
        Ok(Started::New)
    );
    tx.commit().await.unwrap();
    // One that sees the database as it was when it began.
    place
        .run("UPDATE {t}_format SET encryption_required = false")
        .await;
    let mut tx = place.pool.begin().await.unwrap();
    for sql in [
        "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ",
        "SELECT 1",
    ] {
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
    }
    coded.require_encryption().await.unwrap();
    let start = old.start_in(&mut tx, &workflow, "y", &1).await;
    assert!(start.is_err(), "{start:?}");
    drop(tx);
    assert_eq!(
        place
            .ask::<i64>("SELECT count(*) FROM {t}_execution WHERE id = 'y'")
            .await,
        0
    );
    drop((old, coded));
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn tro_001_somebody_is_told_once_in_postgres() {
    let place = Arc::new(place(4).await);
    crate::runner::alerts::a_failure_and_what_waits(&place.store).await;
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn tro_003_nobody_is_told_of_what_was_before_in_postgres() {
    let place = Arc::new(place(4).await);
    crate::runner::alerts::what_was_before(&place.store).await;
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn sta_007_a_store_that_asks_for_a_tenant_in_postgres() {
    let place = Arc::new(place(4).await);
    let store = place.store.clone().tenant_required();
    crate::runner::owners::a_store_for_tenants(&store).await;
    let client = Client::new(store);
    let workflow = Start::new("w").build();
    let mut tx = place.pool.begin().await.unwrap();
    let start = client.start_in(&mut tx, &workflow, "x", &1).await;
    assert_eq!(start, Err(StartError::Store(StoreError::TenantRequired)));
    drop((tx, client));
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn sta_005_who_may_start_it_in_a_transaction() {
    let place = Arc::new(place(2).await);
    let client = Client::new(place.store.clone());
    let workflow = Start::new("w").build().allow(|_, input| *input < 10);
    let mut tx = place.pool.begin().await.unwrap();
    let start = client.start_in(&mut tx, &workflow, "x", &10).await;
    assert_eq!(start, Err(StartError::Forbidden));
    assert_eq!(
        client.start_in(&mut tx, &workflow, "x", &9).await,
        Ok(Started::New)
    );
    tx.commit().await.unwrap();
    drop(client);
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn ops_009_what_ended_long_ago_is_deleted_in_postgres() {
    let place = Arc::new(place(4).await);
    let count = async || {
        let count = place.ask::<i64>("SELECT count(*) FROM {t}_execution");
        usize::try_from(count.await).unwrap()
    };
    let many = 2 * usize::try_from(PURGED_AT_ONCE).unwrap() + 5;
    crate::runner::owners::what_is_deleted(&place.store, many, count).await;
    let left = "SELECT count(*) FROM {t}_record r
        WHERE NOT EXISTS (SELECT 1 FROM {t}_execution e WHERE e.id = r.execution)";
    assert_eq!(place.ask::<i64>(left).await, 0, "no record is left alone");
    ends(place).await;
}

/// An answer comes too late for a child while its parent is being deleted.
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn ops_009_whoever_writes_meanwhile_is_waited_for() {
    let place = Arc::new(place(4).await);
    let child = Start::new("child").build();
    let parent = Start::new("w").child("c", &child).build();
    let client = Client::new(place.store.clone());
    let flows = Flows::new().with(parent.clone()).with(child);
    let (stop, stopped) = oneshot::channel::<()>();
    let runner = Runner::new(&client, place.clone(), flows);
    let running = tokio::spawn(runner.run(async { drop(stopped.await) }));
    for id in ["e", "f"] {
        client.start(&parent, id, &1).await.unwrap();
        client.wait(&parent, id).await.unwrap();
    }
    stop.send(()).unwrap();
    running.await.unwrap().unwrap();
    sleep(Duration::from_millis(50)).await;

    let mut tx = place.pool.begin().await.unwrap();
    let late = format!(
        "UPDATE {}_execution SET late = true WHERE parent = 'e'",
        place.prefix
    );
    let late = sqlx::query(AssertSqlSafe(late));
    let late = late.execute(&mut *tx).await.unwrap();
    assert_eq!(late.rows_affected(), 1);
    let purge = client.purge("w", Duration::from_millis(10));
    let commit = async {
        sleep(Duration::from_millis(300)).await;
        tx.commit().await.unwrap();
    };
    let (gone, ()) = tokio::join!(purge, commit);
    assert_eq!(gone, Ok(2), "only f and its child");
    let left = "SELECT count(*) FROM {t}_execution";
    assert_eq!(place.ask::<i64>(left).await, 2);
    drop(client);
    ends(place).await;
}

/// The times are made with SQL: a schedule comes once a minute at most.
#[cfg(feature = "schedule")]
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn sch_001_schedules_in_postgres() {
    use crate::cron::Schedule;
    async fn add(_: Cx<Arc<Place>>, value: u32) -> Result<u32, Failure> {
        sleep(Duration::from_millis(100)).await;
        Ok(value + 1)
    }
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w").step("a", add).build();
    let run = |cron: &str| {
        let (stop, stopped) = oneshot::channel();
        let schedule = Schedule::cron("s", cron, "UTC").tenant("red");
        let flows = Flows::new().with(workflow.clone());
        let flows = flows.schedule(schedule, &workflow, |tick| {
            u32::try_from(tick.local.len()).unwrap()
        });
        let runner = Runner::new(&Client::new(place.store.clone()), place.clone(), flows);
        let task = tokio::spawn(runner.run(async { _ = stopped.await }));
        Running { stop, task }
    };
    let client = Client::new(place.store.clone());
    let only = async || client.schedules().await.unwrap().remove(0);
    let new_year = "0 0 1 1 *";
    let (one, two) = (run(new_year), run(new_year));
    while client.schedules().await.unwrap().is_empty() {
        sleep(Duration::from_millis(10)).await;
    }
    let next = only().await.next.unwrap();
    assert_eq!(next % 86_400_000, 0, "a midnight");

    // Both of them see it, and one starts it.
    let due = "UPDATE {t}_schedule SET next_at = now() + interval '0.6 seconds'";
    for count in 1..=5 {
        place.run(due).await;
        let before = only().await.next;
        client.set_mode(Mode::Open, "look again").await.unwrap();
        let started = async {
            while only().await.next == before {
                sleep(Duration::from_millis(10)).await;
            }
        };
        timeout(Duration::from_secs(4), started).await.unwrap();
        let schedule = only().await;
        assert_eq!((schedule.next, schedule.skipped), (Some(next), 0));
        let all = "SELECT count(*) FROM {t}_execution";
        assert_eq!(place.ask::<i64>(all).await, count);
        let id = schedule.last.unwrap();
        let ended = client.wait(&workflow, &id).await;
        assert_eq!(ended, Ok(Outcome::Ended(End::Completed(26))));
        assert!(!only().await.is_running);
    }

    // One whose execution before has not ended.
    let last = only().await.last.unwrap();
    place.run("UPDATE {t}_execution SET ended_at = NULL").await;
    assert!(only().await.is_running);
    place
        .run("UPDATE {t}_schedule SET next_at = now() - interval '1 second'")
        .await;
    client.set_mode(Mode::Open, "look again").await.unwrap();
    while only().await.skipped == 0 {
        sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(only().await.last, Some(last));
    place.run("UPDATE {t}_execution SET ended_at = now()").await;

    // Somebody holds it.
    let kim = client.by(Caller::new("kim"));
    kim.hold_schedule("s", "why").await.unwrap();
    place
        .run("UPDATE {t}_schedule SET next_at = now() - interval '1 second'")
        .await;
    client.set_mode(Mode::Open, "look again").await.unwrap();
    sleep(Duration::from_millis(300)).await;
    let schedule = only().await;
    assert!(schedule.is_held && schedule.next.unwrap() < next);
    assert_eq!(schedule.by.unwrap().subject, "kim");
    assert_eq!(schedule.reason.as_deref(), Some("why"));
    kim.release_schedule("s").await.unwrap();
    let released = async {
        while only().await.next != Some(next) {
            sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(Duration::from_secs(2), released).await.unwrap();
    let count = "SELECT count(*) FROM {t}_execution";
    assert_eq!(place.ask::<i64>(count).await, 5);

    // Another rule waits until nobody has this one.
    let deleted = kim.delete_schedule("s").await;
    assert!(matches!(deleted, Err(ActError::NotApplicable(_))));
    one.ends().await;
    let three = run("0 0 2 1 *");
    sleep(Duration::from_millis(500)).await;
    assert_eq!(only().await.cron, new_year);
    two.ends().await;
    let taken = async {
        while only().await.cron == new_year {
            client.set_mode(Mode::Open, "look again").await.unwrap();
            sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(Duration::from_secs(2), taken).await.unwrap();
    assert!(only().await.has_runner);
    three.ends().await;
    assert!(!only().await.has_runner);
    kim.delete_schedule("s").await.unwrap();
    let gone = kim.delete_schedule("s").await;
    assert_eq!(gone, Err(ActError::Store(StoreError::NotFound)));
    drop((client, kim));
    ends(place).await;
}

/// When it is held, whatever was about to start is there, and nothing comes
/// after it.
#[cfg(feature = "schedule")]
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn sch_007_nothing_starts_after_it_is_held() {
    use crate::cron::Schedule;
    let place = Arc::new(place(6).await);
    let workflow = Start::new("w").build();
    let mut running = Vec::new();
    for _ in 0..3 {
        let (stop, stopped) = oneshot::channel();
        let schedule = Schedule::cron("s", "0 0 1 1 *", "UTC");
        let flows = Flows::new().with(workflow.clone());
        let flows = flows.schedule(schedule, &workflow, |_| 1);
        let runner = Runner::new(&Client::new(place.store.clone()), place.clone(), flows);
        let task = tokio::spawn(runner.run(async { _ = stopped.await }));
        running.push(Running { stop, task });
    }
    let client = Client::new(place.store.clone());
    while client.schedules().await.unwrap().is_empty() {
        sleep(Duration::from_millis(10)).await;
    }
    let count = "SELECT count(*) FROM {t}_execution";
    let mut started = 0;
    for round in 0..60u64 {
        let due = "UPDATE {t}_schedule SET next_at = date_trunc('milliseconds', clock_timestamp())";
        place.run(due).await;
        let since = Instant::now();
        let hold = async {
            // To sleep is not exact enough.
            while since.elapsed() < Duration::from_micros(round * 100) {
                tokio::task::yield_now().await;
            }
            client.hold_schedule("s", "why").await.unwrap();
        };
        tokio::join!(place.store.tell_all(), hold);
        let before = place.ask::<i64>(count).await;
        sleep(Duration::from_millis(10)).await;
        assert_eq!(place.ask::<i64>(count).await, before);
        started = before;
        client.release_schedule("s").await.unwrap();
    }
    assert!(started > 0, "it was never close");
    for running in running {
        running.ends().await;
    }
    drop(client);
    ends(place).await;
}

#[cfg(feature = "schedule")]
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn sch_007_a_start_that_comes_too_late() {
    let place = Arc::new(place(4).await);
    crate::runner::times::a_start_that_comes_too_late(&place.store).await;
    ends(place).await;
}

/// The start of the new one and the note in the old one are one write.
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn sto_001_what_every_store_does_in_postgres() {
    use crate::testing::stores;
    // Each with tables of its own.
    macro_rules! all {
        ($($test:ident)+) => {
            tokio::join!($(async {
                let place = place(6).await;
                stores::$test(&place.store).await;
                place.clean_up().await;
            }),+)
        };
    }
    all! {
        all_or_nothing what_was_written what_belongs_together what_it_takes
        who_goes_on_with_it a_sign_of_life another_definition what_it_tells
        what_there_is what_is_deleted schedules
    };
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn tst_001_a_crash_before_and_after_every_write_in_postgres() {
    let last = tokio::sync::Mutex::new(None::<Place>);
    // One after the other: a place takes connections from the other tests.
    let open = async || {
        let mut last = last.lock().await;
        if let Some(place) = last.take() {
            place.clean_up().await;
        }
        let place = place(6).await;
        let store = place.store.clone();
        *last = Some(place);
        store
    };
    crate::testing::tests::every_place(open).await;
    last.into_inner().unwrap().clean_up().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn ops_011_done_again_in_postgres() {
    async fn refuses(_: Cx<Arc<Place>>, _: u32) -> Result<u32, Failure> {
        Err(Failure::refused("no"))
    }
    let place = Arc::new(place(4).await);
    let workflow = Start::new("w").step("a", refuses).build();
    let client = Client::new(place.store.clone()).by(Caller::new("kim"));
    client.start(&workflow, "e", &1).await.unwrap();
    client.start(&workflow, "taken", &1).await.unwrap();
    let running = run(&place.store, &place, &workflow);
    client.wait(&workflow, "e").await.unwrap();
    client.wait(&workflow, "taken").await.unwrap();
    let revision = client.explain("e").await.unwrap().summary.revision;
    let again = |id: &str| Action::Restart { new_id: id.into() };
    let all = "SELECT string_agg(id, ' ' ORDER BY id) FROM {t}_execution";

    let taken = client.act("e", revision, again("taken"), "why").await;
    assert!(
        matches!(taken, Err(ActError::NotApplicable(_))),
        "{taken:?}"
    );
    client.set_mode(Mode::Draining, "why").await.unwrap();
    let closed = client.act("e", revision, again("f"), "why").await;
    assert!(
        matches!(closed, Err(ActError::NotApplicable(_))),
        "{closed:?}"
    );
    client.set_mode(Mode::Open, "why").await.unwrap();
    assert_eq!(
        client.explain("e").await.unwrap().summary.revision,
        revision
    );
    assert_eq!(place.ask::<String>(all).await, "e taken");

    // Two at the same moment, each with an id of its own.
    let (one, two) = tokio::join!(
        client.act("e", revision, again("f"), "why"),
        client.act("e", revision, again("g"), "why"),
    );
    let revision = revision + 1;
    let (applied, stale) = (
        Ok(Acted::Applied { revision }),
        Err(ActError::Stale { revision }),
    );
    let started: String = place.ask(all).await;
    if one.is_ok() {
        assert_eq!((one, two, started.as_str()), (applied, stale, "e f taken"));
    } else {
        assert_eq!((one, two, started.as_str()), (stale, applied, "e g taken"));
    }
    let last = client.history("e").await.unwrap().pop().unwrap();
    assert_eq!(last.what, "restarted");
    written_only_once(&client, &workflow).await;
    let state = "SELECT state || ' ' || (ended_at IS NOT NULL) FROM {t}_execution WHERE id = 'e'";
    assert_eq!(place.ask::<String>(state).await, "failed true");
    running.stop.send(()).unwrap();
    running.task.await.unwrap().unwrap();
    drop(client);
    ends(place).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn ops_015_the_executions_there_are_in_postgres() {
    let place = place(4).await;
    let (one, two) = (Start::new("one").build(), Start::new("two").build());
    let client = Client::new(place.store.clone());
    let of = |tenant: &str| {
        let mut caller = Caller::new("park");
        caller.tenant = Some(tenant.into());
        client.by(caller)
    };
    of("x").start(&one, "a", &1).await.unwrap();
    of("y").start(&two, "b", &1).await.unwrap();
    client.start(&two, "c", &1).await.unwrap();
    let change = "UPDATE {t}_execution SET state = 'held', step = 's', reason = 'why',
          updated_at = now() - interval '1 hour' WHERE id = 'a';
        UPDATE {t}_execution SET state = 'completed', ended_at = now(), parent = 'a' WHERE id = 'b'";
    place.run(change).await;
    let ids = async |client: &Client<PgStore>, filter: Filter| {
        let list = client.list(&filter).await.unwrap();
        let ids = list.executions.into_iter().map(|it| it.id);
        (ids.collect::<Vec<_>>().join(" "), list.next)
    };
    let all = Filter::default;
    let text = |text: &str| Some(text.to_owned());
    let long = Some(Duration::from_secs(1800));
    for (filter, expected) in [
        (all(), "a b c"),
        (
            Filter {
                workflow: text("two"),
                ..all()
            },
            "b c",
        ),
        (
            Filter {
                state: Some(Phase::Held),
                ..all()
            },
            "a",
        ),
        (
            Filter {
                state: Some(Phase::Completed),
                ..all()
            },
            "b",
        ),
        (
            Filter {
                tenant: text("y"),
                ..all()
            },
            "b",
        ),
        (
            Filter {
                parent: text("a"),
                ..all()
            },
            "b",
        ),
        (
            Filter {
                unfinished: true,
                ..all()
            },
            "a c",
        ),
        (
            Filter {
                unchanged_for: long,
                ..all()
            },
            "a",
        ),
        (
            Filter {
                unchanged_for: Some(Duration::MAX),
                ..all()
            },
            "",
        ),
        (
            Filter {
                after: "a".into(),
                ..all()
            },
            "b c",
        ),
    ] {
        assert_eq!(ids(&client, filter.clone()).await.0, expected, "{filter:?}");
    }
    let first = ids(&client, Filter { limit: 2, ..all() }).await;
    assert_eq!(first, ("a b".to_owned(), text("b")));
    assert_eq!(ids(&of("x"), all()).await.0, "a");
    let other = Filter {
        tenant: text("y"),
        ..all()
    };
    assert_eq!(ids(&of("x"), other).await.0, "");
    for summary in client.list(&all()).await.unwrap().executions {
        let same = client.explain(&summary.id).await.unwrap().summary;
        // Here the row was changed by hand.
        let summary = Summary {
            parent: None,
            ..summary
        };
        assert_eq!(summary, same);
    }
    let times: Vec<i64> = client.store.times("a").await.unwrap();
    let started = client.explain("a").await.unwrap().summary.started_at;
    assert!(
        times.len() == 1 && (times[0] - started).abs() < 1_000,
        "{times:?}"
    );
    drop(client);
    place.clean_up().await;
}
