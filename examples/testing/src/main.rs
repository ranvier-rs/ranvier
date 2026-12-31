//! A trip: a seat is reserved, the card is charged, and three days later there
//! is a reminder. What this shows is in `tests.rs`: nothing goes wrong wherever
//! the process dies.
//!
//! ```text
//! cargo test -p example-testing
//! cargo run -p example-testing -- visa    # without the three days
//! cargo run -p example-testing -- stolen
//! ```

#[cfg(test)]
mod tests;

use ranvier::{Client, Cx, Failure, Flow, Flows, MemoryStore, Runner, Store, Workflow};
use serde::{Deserialize, Serialize};
use std::error::Error;
use std::io::Write;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Everybody else: they do not die with the process.
#[derive(Clone, Default)]
struct World(Arc<Mutex<Books>>);

/// What they have, by the key they got.
#[derive(Default)]
struct Books {
    seats: Vec<String>,
    payments: Vec<String>,
    reminders: Vec<String>,
}

impl World {
    fn books(&self) -> MutexGuard<'_, Books> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Trip {
    card: String,
    seat: Option<String>,
}

/// The airline writes the key on the seat. If it is asked again it gives another
/// seat, so that this is not `repeatable`.
async fn reserve(cx: Cx<World>, trip: Trip) -> Result<Trip, Failure> {
    let seat = cx.idempotency_key().to_owned();
    cx.books().seats.push(seat.clone());
    let seat = Some(seat);
    Ok(Trip { seat, ..trip })
}

/// To give back a seat that is free already does no harm.
async fn give_back(cx: Cx<World>, _: Trip, reserved: Trip) -> Result<(), Failure> {
    cx.books()
        .seats
        .retain(|seat| Some(seat) != reserved.seat.as_ref());
    Ok(())
}

/// The bank takes a key only once.
async fn charge(cx: Cx<World>, trip: Trip) -> Result<Trip, Failure> {
    if trip.card == "stolen" {
        return Err(Failure::refused("the bank refuses the card"));
    }
    let key = cx.idempotency_key().to_owned();
    let mut books = cx.books();
    if !books.payments.contains(&key) {
        books.payments.push(key);
    }
    Ok(trip)
}

async fn remind(cx: Cx<World>, trip: Trip) -> Result<Trip, Failure> {
    let key = cx.idempotency_key().to_owned();
    cx.books().reminders.push(key);
    Ok(trip)
}

fn trip(pause: Duration) -> Workflow<World, Trip, Trip> {
    Flow::new("trip")
        .step("reserve", reserve)
        .undo_repeatable(give_back)
        .step("charge", charge)
        .repeatable()
        .sleep("pause", pause)
        .step("remind", remind)
        .build()
}

/// The application creates its runner in one place, and the tests use the same one.
fn runner<S: Store>(client: &Client<S>, world: &World, pause: Duration) -> Runner<S, World> {
    let flows = Flows::new().with(trip(pause));
    Runner::new(client, world.clone(), flows)
}

fn order(card: &str) -> Trip {
    let card = card.to_owned();
    Trip { card, seat: None }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let card = std::env::args().nth(1).unwrap_or("visa".into());
    let (world, pause) = (World::default(), Duration::from_secs(1));
    let client = Client::new(MemoryStore::new());
    tokio::spawn(runner(&client, &world, pause).run(std::future::pending()));
    client.start(&trip(pause), "t-1", &order(&card)).await?;
    let outcome = client.wait(&trip(pause), "t-1").await?;
    let seats = world.books().seats.len();
    Ok(writeln!(std::io::stdout(), "{outcome:?}\nseats: {seats}")?)
}
