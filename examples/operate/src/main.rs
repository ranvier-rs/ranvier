//! A tool for the people who look after the executions of a service. It needs
//! nothing but the database: neither the code of the service nor its secrets.
//!
//! ```text
//! export DATABASE_URL=postgres://user:password@localhost/database
//! cargo run -p example-operate -- serve &
//! cargo run -p example-operate -- list
//! cargo run -p example-operate -- show refund-1
//! OPERATOR=kim cargo run -p example-operate -- \
//!   act refund-1 '{"settle": {"step": "pay", "decision": {"happened": "p-7"}}}' 'the bank has it'
//! OPERATOR=lee cargo run -p example-operate -- act refund-1 '"approve"'
//! ```
//!
//! The other actions are `"reject"`, `"close"` and `{"restart": {"new_id": "refund-2"}}`.

mod desk;
mod service;
#[cfg(test)]
mod tests;

use desk::{act, list, show};
use ranvier::{Caller, Client, PgStore};
use service::{Config, serve};
use sqlx::PgPool;
use std::error::Error;

type Result<T = ()> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

const HELP: &str = "serve | list [workflow] | show <id> | act <id> <action> [reason]";

#[tokio::main]
async fn main() -> Result {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let pool = PgPool::connect(&std::env::var("DATABASE_URL")?).await?;
    let client = Client::new(PgStore::create(pool, "operate_example").await?);
    // A real tool lets people log in, and takes their name from there.
    let operator = std::env::var("OPERATOR").unwrap_or_else(|_| "nobody".to_owned());
    let desk = client.by(Caller::new(operator));
    let text = match args[..] {
        ["serve"] => return serve(&client, &Config::read("examples/operate/service.json")?).await,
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
