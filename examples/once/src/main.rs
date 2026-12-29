//! Comments, which are written into a table and need no workflow. A client that did not
//! get an answer can ask again, and the comment is there once.
//!
//! ```text
//! DATABASE_URL=postgres://… cargo run -p example-once
//! curl localhost:3000/comments -H 'x-user: ann' -H 'idempotency-key: 7f1c' \
//!     -H 'content-type: application/json' -d '{"text": "Good."}' -i
//! ```
//!
//! Send the same again, also to another process: it is the same comment.

mod answers;
#[cfg(test)]
mod tests;

use answers::{Answers, clean_up};
use ranvier_http::{
    CheckError, Contract, Created, FromRequest, Health, Idempotency, Json, Page, PageQuery,
    Problem, Reply, Request, Response, Routes, Server, State, terminated,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;

struct User(String);

/// A proxy in front signs people in and says who they are.
impl<S: Send + Sync> FromRequest<S> for User {
    fn describe(contract: &mut Contract) {
        contract.refuses(401, "nobody has said who asks");
    }

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        let name = request.headers().get("x-user");
        name.and_then(|name| Some(Self(name.to_str().ok()?.to_owned())))
            .ok_or_else(|| Problem::new(401, "nobody has said who asks").into_response())
    }
}

#[derive(Deserialize, JsonSchema)]
struct NewComment {
    text: String,
}

#[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema, sqlx::FromRow)]
struct Comment {
    id: i64,
    author: String,
    text: String,
}

async fn write(
    State(pool): State<PgPool>,
    User(author): User,
    Json(NewComment { text }): Json<NewComment>,
) -> Result<Created<Comment>, Problem> {
    let sql = "INSERT INTO comment (author, text) VALUES ($1, $2) RETURNING id, author, text";
    let written = sqlx::query_as(sql).bind(author).bind(text);
    written
        .fetch_one(&*pool)
        .await
        .map(Created::new)
        .map_err(away)
}

async fn read(State(pool): State<PgPool>, page: PageQuery<100>) -> Result<Page<Comment>, Problem> {
    let after = page.after.map_or(Ok(0), |after| after.parse());
    let after: i64 = after.map_err(|_| Problem::new(400, "there is no such page"))?;
    let sql = "SELECT id, author, text FROM comment WHERE id > $1 ORDER BY id LIMIT $2";
    let found = sqlx::query_as(sql).bind(after).bind(i64::from(page.limit));
    let items: Vec<Comment> = found.fetch_all(&*pool).await.map_err(away)?;
    let is_full = items.len() == page.limit as usize;
    let next = items.last().filter(|_| is_full);
    let next = next.map(|comment| comment.id.to_string());
    Ok(Page { items, next })
}

fn away(error: sqlx::Error) -> Problem {
    eprintln!("the database: {error}");
    Problem::new(503, "try again later")
}

fn routes(pool: &PgPool) -> Routes<PgPool> {
    let once = Idempotency::by(|user: &User| user.0.clone(), Answers(pool.clone()));
    let write_one = Routes::new().post("/", write).policy(once.required());
    let comments = Routes::new().get("/", read).nest("/", write_one);
    Routes::new().nest("/comments", comments).recommended()
}

async fn create(pool: &PgPool) -> sqlx::Result<()> {
    let comment = "CREATE TABLE IF NOT EXISTS comment (
        id bigserial PRIMARY KEY, author text NOT NULL, text text NOT NULL)";
    for table in [comment, answers::TABLE] {
        sqlx::query(table).execute(pool).await?;
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), CheckError> {
    let url = std::env::var("DATABASE_URL").map_err(|_| "DATABASE_URL names a database")?;
    let pool = PgPool::connect(&url).await?;
    create(&pool).await?;
    let sweeps = pool.clone();
    tokio::spawn(async move {
        loop {
            if let Err(error) = clean_up(&sweeps).await {
                eprintln!("the database: {error}");
            }
            tokio::time::sleep(Duration::from_secs(60 * 60)).await;
        }
    });
    let checked = pool.clone();
    let health = Health::new().check("database", move || {
        let pool = checked.clone();
        async move {
            sqlx::query("SELECT 1").execute(&pool).await?;
            Ok(())
        }
    });
    let routes = routes(&pool).nest("/", health.routes());
    let server = Server::bind(([127, 0, 0, 1], 3000), routes.with_state(Arc::new(pool)))?;
    server
        .health(&health)
        .notice(Duration::ZERO)
        .run(terminated())
        .await?;
    Ok(())
}
