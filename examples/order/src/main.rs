//! An order in several steps. If one of them is refused, the ones before it are
//! undone, and the client learns why.
//!
//! ```text
//! cargo run -p example-order
//! curl localhost:3000/orders -H 'content-type: application/json' \
//!   -d '{"id": "o-1", "item": "book", "card": "1234", "email": "kim@example.com"}'
//! ```
//!
//! Send the same again: it is ordered once. With another `id`, try a "piano",
//! which nobody carries, or the cards "declined", "busy" and "silent".

mod shop;
#[cfg(test)]
mod tests;

use ranvier::http::{Json, Problem, Routes, Server, State};
use ranvier::{
    Client, Cx, End, Failure, Flow, Flows, Local, MemoryStore, Outcome, Refusal, Retry, Runner,
    StartError, Workflow,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use shop::{Bank, Shop};
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
struct Order {
    item: String,
    card: String,
    email: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Paid {
    order: Order,
    payment: String,
}

#[derive(Serialize, Deserialize, JsonSchema)]
struct Done {
    parcel: String,
    mailed: bool,
}

async fn reserve(cx: Cx<Shop>, order: Order) -> Result<Order, Failure> {
    if cx.take_from_stock(&order.item) {
        Ok(order)
    } else {
        Err(Failure::refused(format!("there is no {}", order.item)))
    }
}

/// An undo gets what the step got and what it gave.
async fn put_back(cx: Cx<Shop>, order: Order, _: Order) -> Result<(), Failure> {
    cx.put_into_stock(&order.item);
    Ok(())
}

async fn charge(cx: Cx<Shop>, order: Order) -> Result<Paid, Failure> {
    match cx.pay(cx.idempotency_key(), &order.card).await {
        Bank::Paid(payment) => Ok(Paid { order, payment }),
        Bank::Declined => Err(Failure::refused("the card was declined")),
        Bank::Busy => Err(Failure::temporary("the bank is busy")),
        // Was it paid? The order waits for a person who asks the bank.
        Bank::NoAnswer => Err(Failure::unknown("the bank did not answer")),
    }
}

async fn refund(cx: Cx<Shop>, _: Order, paid: Paid) -> Result<(), Failure> {
    cx.pay_back(&paid.payment).await;
    Ok(())
}

async fn ship(cx: Cx<Shop>, paid: Paid) -> Result<String, Failure> {
    cx.hand_to_carrier(&paid.order.item)
        .ok_or_else(|| Failure::refused("no carrier takes it"))
}

async fn thank(cx: Cx<Shop>, paid: Paid) -> Result<(), Failure> {
    cx.mail(&paid.order.email).map_err(Failure::refused)
}

async fn sum_up(
    _: Cx<Shop>,
    (parcel, mail): (String, Result<(), Refusal>),
) -> Result<Done, Failure> {
    let mailed = mail.is_ok();
    Ok(Done { parcel, mailed })
}

fn order() -> Workflow<Shop, Order, Done> {
    let parcel = Flow::new("parcel").step("ship", ship).build();
    let mail = Flow::new("mail").step("thank", thank).build();
    Flow::new("order")
        .step("reserve", reserve)
        .undo(put_back)
        .step("charge", charge)
        .retry(Retry::attempts(3).every(Duration::from_millis(200)))
        .timeout(Duration::from_secs(10))
        .undo(refund)
        // Both at the same time. An order without a mail is still an order.
        .all("send", (parcel, mail.optional()))
        .step("sum-up", sum_up)
        .build()
}

#[derive(Deserialize, JsonSchema)]
struct NewOrder {
    /// The client chooses it: whoever sends an order twice orders once.
    id: String,
    #[serde(flatten)]
    order: Order,
}

/// What the handlers need.
struct Api {
    orders: Local<MemoryStore, Shop>,
    order: Workflow<Shop, Order, Done>,
}

/// If the client goes away in the meantime, the order goes on.
async fn create(State(api): State<Api>, Json(new): Json<NewOrder>) -> Result<Json<Done>, Problem> {
    match api.orders.run(&api.order, &new.id, &new.order).await {
        Ok(Outcome::Ended(End::Completed(done))) => Ok(Json(done)),
        Ok(Outcome::Ended(End::Failed { reason, .. })) => Err(Problem::new(422, reason)),
        Ok(_) => Err(Problem::new(503, "we look into it and write to you")),
        Err(error @ (StartError::BadId | StartError::TooLarge)) => {
            Err(Problem::new(422, error.to_string()))
        }
        Err(error @ (StartError::InputDiffers | StartError::IdTaken)) => {
            Err(Problem::new(409, error.to_string()))
        }
        Err(error) => Err(Problem::new(503, error.to_string())),
    }
}

/// The runner does the steps, and the handlers start orders in it.
fn build(client: &Client<MemoryStore>, shop: Shop) -> (Runner<MemoryStore, Shop>, Arc<Api>) {
    let order = order();
    let runner = Runner::new(client, shop, Flows::new().with(order.clone()));
    let orders = runner.local();
    (runner, Arc::new(Api { orders, order }))
}

fn routes() -> Routes<Api> {
    Routes::new().post("/orders", create)
}

/// Until `stop`. The orders that clients wait for are finished before the runner
/// stops.
async fn serve(
    server: Server,
    runner: Runner<MemoryStore, Shop>,
    stop: impl Future<Output = ()> + Send,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let (answered, all) = oneshot::channel::<()>();
    let server = async {
        server.run(stop).await?;
        drop(answered);
        Ok(())
    };
    let runner = async { Ok(runner.run(async { _ = all.await }).await?) };
    tokio::try_join!(server, runner).map(drop)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    // This one forgets the orders when it stops: a shop would use `PgStore`.
    let client = Client::new(MemoryStore::new());
    let (runner, api) = build(&client, Shop::open());
    let server = Server::bind(([127, 0, 0, 1], 3000), routes().with_state(api))?;
    let ctrl_c = async { _ = tokio::signal::ctrl_c().await };
    serve(server, runner, ctrl_c).await
}
