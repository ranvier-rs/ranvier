//! A change of a salary, for several companies. Who may ask for it is said in
//! one place, no company sees the other ones, and the amounts are encrypted in
//! the journal.
//!
//! ```text
//! head -c 32 /dev/urandom > payroll.key
//! PAYROLL_KEY=payroll.key cargo run -p example-payroll
//! ```

#[cfg(test)]
mod tests;

use ranvier::{
    Caller, Client, Cx, Delegation, Failure, Flow, Flows, Keyring, MemoryStore, Runner, Workflow,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::error::Error;
use std::io::Write;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::oneshot;

type Result<T = ()> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

/// Stands for the program that pays the salaries.
#[derive(Clone, Default)]
struct Payroll(Arc<Mutex<Month>>);

#[derive(Default)]
struct Month {
    is_closed: bool,
    salaries: HashMap<String, u32>,
}

impl Payroll {
    fn month(&self) -> MutexGuard<'_, Month> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Change {
    employee: String,
    salary: u32,
}

/// Gives the salary before.
async fn change(cx: Cx<Payroll>, change: Change) -> std::result::Result<Option<u32>, Failure> {
    let mut month = cx.month();
    if month.is_closed {
        return Err(Failure::refused("the month is closed"));
    }
    Ok(month.salaries.insert(change.employee, change.salary))
}

/// It does not matter where the start comes from: this is asked every time.
fn change_salary() -> Workflow<Payroll, Change, Option<u32>> {
    let flow = Flow::new("change-salary").step("change", change);
    flow.build().allow(|caller, change| {
        caller.roles.iter().any(|role| role == "hr") && caller.subject != change.employee
    })
}

/// Only what has the key can read an amount. And who forgets to say for which
/// company they ask gets an error, not all of them.
fn store(keys: Keyring) -> MemoryStore {
    MemoryStore::new().codec(keys).tenant_required()
}

/// The person in front of the web application, which has a credential of its
/// own. What it may do is in its configuration. Everything else comes with the
/// request, and gets no further than that.
fn person(name: &str, company: &str, roles: &[String]) -> Result<Caller> {
    let scope = Delegation::in_tenants(["red", "blue"]).roles(["hr"]);
    let desk = Caller::new("web-desk");
    Ok(desk.acting_for(&scope, name, Some(company), roles)?)
}

/// Deletes what ended long ago, as it is done once a day.
async fn clean_up(client: &Client<MemoryStore>) -> Result<u64> {
    let year = Duration::from_secs(365 * 24 * 60 * 60);
    let everywhere = client.by(Caller::new("clean-up")).across_tenants();
    Ok(everywhere.purge("change-salary", year).await?)
}

#[tokio::main]
async fn main() -> Result {
    let key = std::fs::read(std::env::var("PAYROLL_KEY")?)?;
    let key = key.try_into().map_err(|_| "a key has 32 bytes")?;
    let client = Client::new(store(Keyring::new("2027", key)));
    let payroll = Payroll::default();
    let (stop, stopped) = oneshot::channel::<()>();
    let flows = Flows::new().with(change_salary());
    let runner = Runner::new(&client, payroll.clone(), flows);
    let runner = tokio::spawn(runner.run(async { _ = stopped.await }));

    let mut out = std::io::stdout();
    let raise = Change {
        employee: "lee".into(),
        salary: 4200,
    };
    let own = client.by(person("lee", "red", &["hr".into()])?);
    let refused = own.start(&change_salary(), "lee-1", &raise).await;
    writeln!(out, "Lee: {refused:?}")?;

    payroll.month().is_closed = true;
    let kim = client.by(person("kim", "red", &["hr".into()])?);
    kim.start(&change_salary(), "lee-1", &raise).await?;
    let outcome = kim.wait(&change_salary(), "lee-1").await?;
    writeln!(out, "Kim: {outcome:?}")?;

    payroll.month().is_closed = false;
    kim.restart(&change_salary(), "lee-1", "lee-2").await?;
    let outcome = kim.wait(&change_salary(), "lee-2").await?;
    writeln!(out, "Kim, a month later: {outcome:?}")?;

    let other = client.by(person("kim", "blue", &["hr".into()])?);
    let missing = other.explain("lee-2").await;
    writeln!(out, "Kim in another company: {missing:?}")?;
    writeln!(out, "{} are old enough to go", clean_up(&client).await?)?;
    drop(stop);
    Ok(runner.await??)
}
