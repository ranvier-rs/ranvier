//! A service whose executions wait for people, and two ways for those people to decide: over
//! HTTP, and with a tool that needs nothing but the database, neither the code of the
//! service nor its secrets.
//!
//! ```text
//! export DATABASE_URL=postgres://user:password@localhost/database
//! export KIM=$(openssl rand -hex 32) LEE=$(openssl rand -hex 32) OPERATORS=operators.json
//! echo '[{"token": "'$KIM'", "subject": "kim", "all_tenants": true, "roles": ["operator"]},
//!   {"token": "'$LEE'", "subject": "lee", "all_tenants": true, "roles": ["operator"]}]' > $OPERATORS
//! export AUDIT_KEY=audit.key; head -c 32 /dev/urandom > $AUDIT_KEY
//! cargo run -p example-operate -- serve &
//!
//! curl localhost:9090/v1/executions?state=held -H "authorization: Bearer $KIM"
//! curl localhost:9090/v1/executions/refund-1 -H "authorization: Bearer $KIM"
//! curl localhost:9090/v1/executions/refund-1/actions -H "authorization: Bearer $KIM" \
//!     -H 'content-type: application/json' -d '{"revision": 3, "reason": "the bank has it",
//!     "action": {"kind": "happened", "step": "pay", "value": "p-7"}}'
//! curl localhost:9090/v1/executions/refund-1/actions -H "authorization: Bearer $LEE" \
//!     -H 'content-type: application/json' -d '{"revision": 4, "action": {"kind": "approve"}}'
//!
//! curl localhost:9090/metrics -H "authorization: Bearer $KIM"
//! cargo run -p example-operate -- audit
//!
//! cargo run -p example-operate -- list
//! cargo run -p example-operate -- show refund-1
//! OPERATOR=kim cargo run -p example-operate -- act refund-1 '"close"' 'paid by hand'
//! OPERATOR=lee cargo run -p example-operate -- act refund-1 '"approve"'
//! ```
//!
//! With `COLLECTOR=http://localhost:4318` it sends traces and metrics to an OpenTelemetry
//! collector.
//!
//! The other actions of the tool are `"reject"`, `{"restart": {"new_id": "refund-2"}}` and
//! `{"settle": {"step": "pay", "decision": {"happened": "p-7"}}}`.

mod desk;
mod service;
#[cfg(test)]
mod tests;

use desk::{act, list, show};
use ranvier::{Caller, Client, PgStore};
use ranvier_audit::{Entry, File, Keys, Log};
use serde_json::json;
use service::{Config, serve};
use sqlx::PgPool;
use std::error::Error;
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

type Result<T = ()> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

const HELP: &str = "serve | audit | archive <folder> | grant <name> <role> | list [workflow] | show <id> | act <id> <action> [reason]";

/// The log is stored next to the executions. Whoever has the key can seal, so keep the key out
/// of the database.
async fn audit(pool: PgPool) -> Result<Log> {
    let key = std::fs::read(std::env::var("AUDIT_KEY")?)?;
    let key = key.try_into().map_err(|_| "a key has 32 bytes")?;
    Ok(Log::create(pool, "operate_example", Keys::new("2027", key)).await?)
}

/// Gives somebody a role. The change and its log entry are committed together or not at all.
async fn grant(pool: &PgPool, log: &Log, by: &Caller, name: &str, role: &str) -> Result {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO operate_example_role (name, role) VALUES ($1, $2)
         ON CONFLICT (name) DO UPDATE SET role = excluded.role",
    )
    .bind(name)
    .bind(role)
    .execute(&mut *tx)
    .await?;
    let entry = Entry::new(by, "role.grant")
        .on(format!("person/{name}"))
        .detail(json!({"role": role}));
    log.record(&mut tx, entry).await?;
    tx.commit().await?;
    Ok(())
}

/// Archives entries older than a year into files. Returns how many there were.
async fn archive(log: &Log, folder: &str) -> Result<u32> {
    let year = Duration::from_secs(365 * 24 * 3600);
    let keep = async |file: File| {
        let path = Path::new(folder).join(&file.name);
        // Once this returns `Ok`, the entries are deleted. The file has to be safely stored by then.
        let mut to = tokio::fs::File::create(path).await?;
        to.write_all(&file.content).await?;
        Ok(to.sync_all().await?)
    };
    Ok(log.archive(year, keep).await?)
}

#[tokio::main]
async fn main() -> Result {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let pool = PgPool::connect(&std::env::var("DATABASE_URL")?).await?;
    let client = Client::new(PgStore::create(pool.clone(), "operate_example").await?);
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS operate_example_role (name text PRIMARY KEY, role text)",
    )
    .execute(&pool)
    .await?;
    // A real tool lets people log in, and takes their name from there.
    let operator = std::env::var("OPERATOR").unwrap_or_else(|_| "nobody".to_owned());
    let operator = Caller::new(operator);
    let desk = client.by(operator.clone());
    let text = match args[..] {
        ["serve"] => {
            let config = Config::read("examples/operate/service.json")?;
            return serve(&client, &config, audit(pool).await?).await;
        }
        ["grant", name, role] => {
            let log = audit(pool.clone()).await?;
            grant(&pool, &log, &operator, name, role).await?;
            format!("{name} has the role {role}")
        }
        ["archive", folder] => {
            let files = archive(&audit(pool).await?, folder).await?;
            format!("{files} files")
        }
        ["audit"] => {
            let checked = audit(pool).await?.check(&[]).await?;
            serde_json::to_string_pretty(&checked)?
        }
        ["list"] => list(&desk, None).await?,
        ["list", workflow] => list(&desk, Some(workflow)).await?,
        ["show", id] => show(&desk, id).await?,
        ["act", id, action] => act(&desk, id, action, "").await?,
        ["act", id, action, reason] => act(&desk, id, action, reason).await?,
        _ => HELP.to_owned(),
    };
    #[allow(clippy::print_stdout, reason = "that is what it is for")]
    {
        println!("{text}");
    }
    Ok(())
}
