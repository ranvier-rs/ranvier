//! They need a database: `RANVIER_TEST_PG=postgres://… cargo test -- --ignored`.

use super::*;
use ranvier::{End, Outcome, StoreError};
use sqlx::AssertSqlSafe;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// A webhook that gives these answers, the last one again and again. An empty
/// one ends the connection.
async fn webhook(answers: &'static [&'static str]) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = requests.clone();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"full") {
                assert!(stream.read_buf(&mut request).await.unwrap() > 0);
            }
            let number = {
                let mut seen = seen.lock().unwrap();
                seen.push(String::from_utf8(request).unwrap());
                seen.len()
            };
            let answer = answers[number.min(answers.len()) - 1];
            if !answer.is_empty() {
                let answer =
                    format!("HTTP/1.1 {answer}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                stream.write_all(answer.as_bytes()).await.unwrap();
            }
        }
    });
    (url, requests)
}

/// A schema and a file of its own for a test.
struct Place {
    pool: PgPool,
    client: Client<PgStore>,
    name: String,
    file: PathBuf,
}

impl Place {
    async fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let count = COUNT.fetch_add(1, Ordering::SeqCst);
        let name = format!("alerts_{}_{count}", now.as_micros());
        let url = std::env::var("RANVIER_TEST_PG").expect("RANVIER_TEST_PG names a database");
        let options: PgConnectOptions = url.parse().unwrap();
        let options = options.options([("search_path", &name)]);
        let pool = PgPoolOptions::new().max_connections(4);
        let pool = pool.connect_with(options).await.unwrap();
        for sql in [format!("CREATE SCHEMA {name}"), COOLDOWN.to_owned()] {
            sqlx::query(AssertSqlSafe(sql))
                .execute(&pool)
                .await
                .unwrap();
        }
        Self {
            client: Client::new(PgStore::create(pool.clone(), "alert").await.unwrap()),
            file: std::env::temp_dir().join(format!("{name}.log")),
            name,
            pool,
        }
    }

    async fn raise(&self) -> Option<String> {
        let alert = Alert {
            rule: "disk".into(),
            text: "The disk is full".into(),
        };
        raise(&self.pool, &self.client, &alert).await.unwrap()
    }

    fn run(
        &self,
        webhook: &str,
    ) -> (
        oneshot::Sender<()>,
        JoinHandle<std::result::Result<(), StoreError>>,
    ) {
        let app = App {
            http: http(),
            webhook: webhook.to_owned(),
            file: self.file.clone(),
        };
        let (stop, stopped) = oneshot::channel();
        let runner = runner(&self.client, app);
        (stop, tokio::spawn(runner.run(async { _ = stopped.await })))
    }

    /// Runs until the alert goes no further, and gives how it stands.
    async fn play(&self, webhook: &str, id: &str) -> Outcome<String> {
        let (stop, ran) = self.run(webhook);
        let outcome = self.client.wait(&alert_delivery(), id).await.unwrap();
        stop.send(()).unwrap();
        ran.await.unwrap().unwrap();
        outcome
    }

    async fn state(&self) -> (String, Option<String>) {
        let mut latest = latest(&self.pool).await.unwrap();
        assert_eq!(latest.len(), 1);
        let (_, state, reason) = latest.remove(0);
        (state, reason)
    }

    async fn clean_up(self) {
        let sql = format!("DROP SCHEMA {} CASCADE", self.name);
        sqlx::query(AssertSqlSafe(sql))
            .execute(&self.pool)
            .await
            .unwrap();
        _ = std::fs::remove_file(self.file);
    }
}

fn arrived(outcome: &Outcome<String>) -> &str {
    let Outcome::Ended(End::Completed(proof)) = outcome else {
        panic!("{outcome:?}");
    };
    proof
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn an_alert_is_raised_and_sent_once() {
    let place = Place::new().await;
    let (url, requests) = webhook(&["200 OK"]).await;
    let id = place.raise().await.unwrap();
    assert_eq!(place.raise().await, None, "it was just raised");
    // The second time it was already sent.
    for _ in 0..2 {
        assert_eq!(arrived(&place.play(&url, &id).await), "HTTP 200");
    }
    assert_eq!(place.state().await, ("completed".into(), None));
    assert_eq!(requests.lock().unwrap().len(), 1);
    place.clean_up().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn an_alert_that_the_webhook_does_not_take_is_in_the_file() {
    let place = Place::new().await;
    let (url, requests) = webhook(&["503 Busy\r\nretry-after: 2", "500 Broken"]).await;
    let id = place.raise().await.unwrap();
    let since = Instant::now();
    let outcome = place.play(&url, &id).await;
    // Two seconds because the webhook said so, and two because it is the second time.
    assert!(since.elapsed() > Duration::from_millis(3900));
    assert_eq!(arrived(&outcome), place.file.display().to_string());
    let text = std::fs::read_to_string(&place.file).unwrap();
    assert_eq!(text, "disk: The disk is full\n");
    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 3);
    let key = |request: &String| {
        let line = request
            .lines()
            .find(|line| line.starts_with("idempotency-key"));
        line.unwrap().to_owned()
    };
    assert!(
        requests
            .iter()
            .all(|request| key(request) == key(&requests[0]))
    );
    place.clean_up().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn an_alert_that_may_have_arrived_waits_for_a_person() {
    let place = Place::new().await;
    let (url, requests) = webhook(&["", "200 OK"]).await;
    let id = place.raise().await.unwrap();
    for _ in 0..2 {
        let outcome = place.play(&url, &id).await;
        assert!(matches!(outcome, Outcome::Held(_)), "{outcome:?}");
    }
    let (state, reason) = place.state().await;
    assert_eq!(state, "held");
    assert!(reason.unwrap().contains("there was no answer"));
    assert_eq!(requests.lock().unwrap().len(), 1);
    // Whoever looks was told, although every process ended at once: the next one
    // does it.
    let (stop, ran) = place.run(&url);
    let text = loop {
        if let Ok(text) = std::fs::read_to_string(&place.file) {
            break text;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    stop.send(()).unwrap();
    ran.await.unwrap().unwrap();
    let told = format!("somebody has to look: {id} is held: ");
    assert!(text.starts_with(&told), "{text}");
    assert_eq!(text.lines().count(), 1, "{text}");
    place.clean_up().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn an_alert_does_not_follow_a_redirect() {
    let place = Place::new().await;
    let (url, requests) = webhook(&["302 Found\r\nlocation: /elsewhere", "200 OK"]).await;
    let id = place.raise().await.unwrap();
    let outcome = place.play(&url, &id).await;
    assert_eq!(arrived(&outcome), place.file.display().to_string());
    assert_eq!(requests.lock().unwrap().len(), 1);
    place.clean_up().await;
}
