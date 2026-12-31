//! A trip was booked with version 1 of a program, and is paid when version 2
//! runs.
//!
//! ```text
//! cargo run -p example-upgrade            # the trip goes on
//! cargo run -p example-upgrade -- check   # would it? For a deployment pipeline
//! cargo run -p example-upgrade -- plans   # the definitions of this build
//! ```

mod old;
#[cfg(test)]
mod tests;

use ranvier::{
    Answer, Client, Cx, Failure, Flow, Flows, Handle, MemoryStore, Outcome, ReplaceError, Retry,
    Runner, Signal, StoreError, Upgrade, Workflow, tooling,
};
use serde::{Deserialize, Serialize};
use std::error::Error;
use std::io::Write;
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::oneshot;

/// The hotels and insurers are a list of what they were asked.
#[derive(Clone, Default)]
struct Office {
    done: Arc<Mutex<Vec<String>>>,
}

impl Office {
    fn does(&self, what: impl Into<String>) {
        let mut done = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        done.push(what.into());
    }
}

const PAID: Signal<u32> = Signal::new("paid");
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Version 1 had only the number.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Booking {
    number: u32,
    insured: bool,
}

async fn reserve(cx: Cx<Office>, place: String) -> Result<Booking, Failure> {
    cx.does(format!("reserve a room in {place}"));
    let insured = false;
    Ok(Booking { number: 8, insured })
}

async fn cancel(cx: Cx<Office>, _: String, booking: Booking) -> Result<(), Failure> {
    cx.does(format!("cancel the room {}", booking.number));
    Ok(())
}

async fn insure(cx: Cx<Office>, booking: Booking) -> Result<Booking, Failure> {
    cx.does(format!("insure the room {}", booking.number));
    let insured = true;
    Ok(Booking { insured, ..booking })
}

async fn end_insurance(cx: Cx<Office>, _: Booking, booking: Booking) -> Result<(), Failure> {
    cx.does(format!("end the insurance of the room {}", booking.number));
    Ok(())
}

async fn ticket(
    _: Cx<Office>,
    (booking, paid): (Booking, Option<Answer<u32>>),
) -> Result<String, Failure> {
    if paid.is_none() {
        return Err(Failure::refused("nobody paid"));
    }
    let insurance = if booking.insured { "with" } else { "without" };
    let number = booking.number;
    Ok(format!(
        "a ticket for the room {number} {insurance} insurance"
    ))
}

/// Version 2 changes the type of a booking, renames the step that makes it,
/// adds one step, and removes another.
fn trip(attempts: u32) -> Workflow<Office, String, String> {
    Flow::new("trip")
        .version("2")
        .step("reserve", reserve)
        .retry(Retry::attempts(attempts))
        .undo(cancel)
        .step("insure", insure)
        .undo(end_insurance)
        .wait_for(&PAID, DAY)
        .step("ticket", ticket)
        .upgrade(from_version_1())
        .build()
}

fn from_version_1() -> Upgrade {
    let insured = false;
    Upgrade::from("1")
        .renamed("book", "reserve")
        .value("book", move |number: u32| Ok(Booking { number, insured }))
        .removed("fax")
        // Trips that were already past this step were never insured.
        .inserted("insure", |booking: Booking| Ok(booking))
}

fn flows() -> Flows<Office> {
    Flows::new().with(trip(3))
}

/// The hotels are slow today. An admin page for operators would call this. Every
/// process has its own runner, so call it in each of them.
async fn be_patient(handle: &Handle<MemoryStore, Office>) -> Result<(), ReplaceError> {
    handle.replace(&trip(50)).await
}

/// In reality this opens the database. Here it is a store in which yesterday's
/// version has booked a trip.
async fn open() -> Result<MemoryStore, StoreError> {
    let store = MemoryStore::new();
    yesterday(&Client::new(store.clone()), &Office::default()).await?;
    Ok(store)
}

async fn yesterday(client: &Client<MemoryStore>, office: &Office) -> Result<(), StoreError> {
    let (stop, stopped) = oneshot::channel::<()>();
    let runner = Runner::new(client, office.clone(), Flows::new().with(old::trip()));
    let runner = tokio::spawn(runner.run(async { _ = stopped.await }));
    let place = "Lisbon".to_owned();
    let started = client.start(&old::trip(), "t-1", &place).await;
    started.map_err(|_| StoreError::Unavailable)?;
    while client.explain("t-1").await?.awaited.is_empty() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    drop(stop);
    runner.await.map_err(|_| StoreError::Unavailable)?
}

async fn today() -> Result<(), Box<dyn Error>> {
    let client = Client::new(MemoryStore::new());
    let office = Office::default();
    yesterday(&client, &office).await?;

    let (stop, stopped) = oneshot::channel::<()>();
    let runner = Runner::new(&client, office.clone(), flows());
    let handle = runner.handle();
    let runner = tokio::spawn(runner.run(async { _ = stopped.await }));
    be_patient(&handle).await?;
    client.signal("t-1", &PAID, &120).await?;
    let outcome: Outcome<String> = client.wait(&trip(3), "t-1").await?;
    drop(stop);
    runner.await??;

    let done = office.done.lock().unwrap_or_else(PoisonError::into_inner);
    Ok(writeln!(
        std::io::stdout(),
        "{}\n{outcome:?}",
        done.join("\n")
    )?)
}

#[tokio::main]
async fn main() -> Result<ExitCode, Box<dyn Error>> {
    // Handles `plans`, `check`, and `prefer`. All other arguments are for the program itself.
    let args = std::env::args().skip(1);
    if let Some(code) = tooling::run(args, &flows(), open).await {
        return Ok(code);
    }
    today().await?;
    Ok(ExitCode::SUCCESS)
}
