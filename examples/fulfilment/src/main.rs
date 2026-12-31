//! An order for the office. A large one waits for a manager, its lines are
//! packed side by side, and another workflow ships the parcels.
//!
//! ```text
//! cargo run -p example-fulfilment -- chair lamp        # nobody is asked
//! cargo run -p example-fulfilment -- chair lamp desk   # a manager agrees
//! cargo run -p example-fulfilment -- chair piano       # and no carrier takes it
//! ```

#[cfg(test)]
mod tests;

use ranvier::{
    Answer, Caller, Choice, Client, Cx, Failure, Flow, Flows, MemoryStore, Outcome, Runner, Signal,
    SignalError, Workflow,
};
use serde::{Deserialize, Serialize};
use std::error::Error;
use std::io::Write;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::oneshot;

/// The people who pack and drive are a list of what they did.
#[derive(Clone, Default)]
struct Shop {
    done: Arc<Mutex<Vec<String>>>,
}

impl Shop {
    fn does(&self, what: impl Into<String>) {
        let mut done = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        done.push(what.into());
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Order {
    items: Vec<String>,
    price: u32,
}

/// The code that waits and the code that answers use the same constant. It defines
/// the type of the answer and who may give it.
const APPROVAL: Signal<bool> =
    Signal::new("approval").allow(|caller, _| caller.roles.iter().any(|role| role == "manager"));

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// The workflow decides what an answer means, and what it means if there is none.
async fn decide(
    _: Cx<Shop>,
    (order, answer): (Order, Option<Answer<bool>>),
) -> Result<Order, Failure> {
    match answer {
        Some(answer) if answer.value => Ok(order),
        Some(answer) => {
            let who = answer.by.subject;
            Err(Failure::refused(format!("{who} does not want it")))
        }
        None => Err(Failure::refused("nobody answered within a day")),
    }
}

async fn items(_: Cx<Shop>, order: Order) -> Result<Vec<String>, Failure> {
    Ok(order.items)
}

async fn pack(cx: Cx<Shop>, item: String) -> Result<String, Failure> {
    cx.does(format!("pack the {item}"));
    Ok(item)
}

async fn unpack(cx: Cx<Shop>, item: String, _: String) -> Result<(), Failure> {
    cx.does(format!("unpack the {item}"));
    Ok(())
}

fn fulfilment() -> Workflow<Shop, Order, String> {
    let ask = Flow::new("ask")
        .wait_for(&APPROVAL, DAY)
        .step("decide", decide)
        .build();
    let as_it_is = Flow::new("as-it-is").build();
    let line = Flow::new("line").step("pack", pack).undo(unpack).build();
    Flow::new("fulfilment")
        .choose(
            "approval",
            Choice::when(|order: &Order| order.price > 500, ask).otherwise(as_it_is),
        )
        .step("items", items)
        // One branch for each item, with at most two running at the same time.
        .each("lines", 2, line)
        .child("ship", &shipping())
        .build()
}

async fn book(cx: Cx<Shop>, items: Vec<String>) -> Result<Vec<String>, Failure> {
    cx.does("book a carrier");
    Ok(items)
}

async fn call_off(cx: Cx<Shop>, _: Vec<String>, _: Vec<String>) -> Result<(), Failure> {
    cx.does("call the carrier off");
    Ok(())
}

async fn hand_over(cx: Cx<Shop>, items: Vec<String>) -> Result<String, Failure> {
    if items.iter().any(|item| item == "piano") {
        return Err(Failure::refused("no carrier takes a piano"));
    }
    cx.does("hand it to the carrier");
    Ok(format!("{} parcels are on the way", items.len()))
}

/// A separate execution: another service could run it, and other workflows can
/// start it as well.
fn shipping() -> Workflow<Shop, Vec<String>, String> {
    Flow::new("shipping")
        .step("book", book)
        .undo(call_off)
        .sleep("until-it-is-there", Duration::from_secs(1))
        .step("hand-over", hand_over)
        .build()
}

/// Anyone who is not a manager gets `SignalError::Forbidden`.
async fn answer(
    client: &Client<MemoryStore>,
    who: Caller,
    order: &str,
    yes: bool,
) -> Result<(), SignalError> {
    client.by(who).signal(order, &APPROVAL, &yes).await
}

fn runner(client: &Client<MemoryStore>, shop: Shop) -> Runner<MemoryStore, Shop> {
    let flows = Flows::new().with(fulfilment()).with(shipping());
    Runner::new(client, shop, flows)
}

fn order(items: Vec<String>) -> Order {
    let price = |item: &String| match item.as_str() {
        "lamp" => 50,
        "chair" => 100,
        "desk" => 400,
        _ => 3_000,
    };
    let price = items.iter().map(price).sum();
    Order { items, price }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let order = order(std::env::args().skip(1).collect());
    let shop = Shop::default();
    let client = Client::new(MemoryStore::new());
    let (stop, stopped) = oneshot::channel::<()>();
    let runner = runner(&client, shop.clone()).run(async { _ = stopped.await });
    let runner = tokio::spawn(runner);

    client.start(&fulfilment(), "o-1", &order).await?;
    if order.price > 500 {
        let mut kim = Caller::new("kim");
        kim.roles = vec!["manager".into()];
        // It does not matter whether the order waits for it already.
        answer(&client, kim, "o-1", true).await?;
    }
    let outcome: Outcome<String> = client.wait(&fulfilment(), "o-1").await?;
    drop(stop);
    runner.await??;

    let done = shop.done.lock().unwrap_or_else(PoisonError::into_inner);
    Ok(writeln!(
        std::io::stdout(),
        "{}\n{outcome:?}",
        done.join("\n")
    )?)
}
