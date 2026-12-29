//! They need a database: `RANVIER_TEST_PG=postgres://… cargo test -- --ignored`.

use super::*;
use ranvier_http::{Body, Claim, Claimed, Endpoint, IdempotencyStore, http};
use sqlx::AssertSqlSafe;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// A schema of its own for a test.
async fn place() -> (PgPool, String) {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let count = COUNT.fetch_add(1, Ordering::SeqCst);
    let name = format!("once_{}_{count}", now.as_micros());
    let url = std::env::var("RANVIER_TEST_PG").expect("RANVIER_TEST_PG names a database");
    let options: PgConnectOptions = url.parse().unwrap();
    let options = options.options([("search_path", &name)]);
    let pool = PgPoolOptions::new().max_connections(8);
    let pool = pool.connect_with(options).await.unwrap();
    let schema = AssertSqlSafe(format!("CREATE SCHEMA {name}"));
    sqlx::query(schema).execute(&pool).await.unwrap();
    create(&pool).await.unwrap();
    (pool, name)
}

async fn leave(pool: PgPool, name: String) {
    let schema = AssertSqlSafe(format!("DROP SCHEMA {name} CASCADE"));
    sqlx::query(schema).execute(&pool).await.unwrap();
}

async fn write(at: &Endpoint, user: &str, key: &str, text: &str) -> (u16, bool, String) {
    let request = http::Request::post("/comments")
        .header("x-user", user)
        .header("idempotency-key", key)
        .header("content-type", "application/json");
    let body = Body::from(format!(r#"{{"text": "{text}"}}"#));
    let mut answer = at.ask(request.body(body).unwrap()).await;
    let read = answer.body_mut().read(10_000).await.unwrap();
    let is_again = answer.headers().contains_key("idempotency-replayed");
    let text = String::from_utf8(read.to_vec()).unwrap();
    (answer.status().as_u16(), is_again, text)
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_comment_is_written_once() {
    let (pool, name) = place().await;
    // Two processes, and a client that asks both of them many times at once.
    let processes = [(); 2].map(|()| routes(&pool).with_state(Arc::new(pool.clone())));
    let mut asks = tokio::task::JoinSet::new();
    for turn in 0..20 {
        let process = processes[turn % 2].clone();
        asks.spawn(async move { write(&process, "ann", "k", "Good.").await });
    }
    let mut written = 0;
    while let Some(answer) = asks.join_next().await {
        let (status, is_again, _) = answer.unwrap();
        assert!([201, 409].contains(&status), "{status}");
        written += u32::from(status == 201 && !is_again);
    }
    assert_eq!(written, 1);
    let again = write(&processes[1], "ann", "k", "Good.").await;
    let comment = r#"{"id":1,"author":"ann","text":"Good."}"#;
    assert_eq!(again, (201, true, comment.to_owned()));
    assert_eq!(write(&processes[0], "ann", "k", "Bad.").await.0, 422);
    assert_eq!(write(&processes[0], "bob", "k", "Good.").await.0, 201);
    let count = sqlx::query_scalar("SELECT count(*) FROM comment");
    let count: i64 = count.fetch_one(&pool).await.unwrap();
    assert_eq!(count, 2);
    leave(pool, name).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_place_that_is_over_is_free() {
    let (pool, name) = place().await;
    let answers = Answers(pool.clone());
    let (one, two) = (&Claim::new("p", "f", "1"), &Claim::new("p", "f", "2"));
    let minute = Duration::from_secs(60);
    let taken = |answer: Option<&[u8]>| Claimed::Taken {
        fingerprint: "f".to_owned(),
        answer: answer.map(<[u8]>::to_vec),
    };
    assert_eq!(answers.begin(one, minute).await.unwrap(), Claimed::New);
    assert_eq!(answers.begin(two, minute).await.unwrap(), taken(None));
    answers.finish(two, None).await.unwrap();
    assert_eq!(answers.begin(two, minute).await.unwrap(), taken(None));
    answers.finish(one, None).await.unwrap();
    assert_eq!(
        answers.begin(two, Duration::ZERO).await.unwrap(),
        Claimed::New
    );
    assert_eq!(answers.begin(one, minute).await.unwrap(), Claimed::New);
    answers.finish(two, Some((b"late", minute))).await.unwrap();
    assert_eq!(answers.begin(two, minute).await.unwrap(), taken(None));
    answers.finish(one, Some((b"it", minute))).await.unwrap();
    assert_eq!(
        answers.begin(two, minute).await.unwrap(),
        taken(Some(b"it"))
    );
    assert_eq!(clean_up(&pool).await.unwrap(), 0);
    answers
        .finish(one, Some((b"it", Duration::ZERO)))
        .await
        .unwrap();
    assert_eq!(clean_up(&pool).await.unwrap(), 1);
    leave(pool, name).await;
}
