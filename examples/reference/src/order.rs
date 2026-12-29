//! What happens to an order. Everything that is only in the database is one with the
//! journal, and the bank is asked with a key: so there is little that a person has to find out.

use crate::bank::{Bank, Payment};
use ranvier::{
    Answer, Client, Cx, Failure, Flow, Flows, PgStore, Retry, Schedule, Signal, Trouble, Tx,
    Workflow,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const SECOND: Duration = Duration::from_secs(1);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// So long somebody can ask what has become of an order.
const KEPT: Duration = Duration::from_secs(90 * 24 * 60 * 60);

/// How many of something, and who gets them. It is encrypted in the journal.
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub(crate) struct Order {
    pub(crate) item: String,
    #[schemars(range(min = 1, max = 100))]
    pub(crate) count: i32,
    pub(crate) card: String,
    pub(crate) address: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Priced {
    order: Order,
    cents: i64,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub(crate) struct Parcel {
    pub(crate) tracking: String,
}

/// How the wait for the warehouse ends.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum Word {
    Sent(Parcel),
    CalledOff,
}

/// Either the warehouse says that it is on its way, or the customer does not want it any more.
/// It is one signal, since only its first answer counts: nobody gets the money back for a
/// parcel that is on its way.
pub(crate) const WORD: Signal<Word> = Signal::new("word").allow(|caller, word| match word {
    Word::Sent(_) => caller.roles.iter().any(|role| role == "warehouse"),
    Word::CalledOff => caller.subject == WEBSITE,
});

/// Why an order has failed that its customer has cancelled.
pub(crate) const CALLED_OFF: &str = "it was cancelled";

/// Who asks for all customers.
pub(crate) const WEBSITE: &str = "website";

/// What the steps need.
pub(crate) struct Shop {
    pub(crate) bank: Bank,
    pub(crate) client: Client<PgStore>,
}

/// If the order is undone for any reason, it is there again.
async fn reserve(_: Cx<Shop>, mut tx: Tx, order: Order) -> Result<Priced, Failure> {
    let price: Option<i64> = sqlx::query_scalar(
        "UPDATE item SET stock = stock - $2 WHERE name = $1 AND stock >= $2 RETURNING cents",
    )
    .bind(&order.item)
    .bind(order.count)
    .fetch_optional(&mut *tx)
    .await
    .map_err(Failure::database)?;
    let price = price.ok_or_else(|| Failure::refused("there are not enough of them"))?;
    let cents = price * i64::from(order.count);
    Ok(Priced { order, cents })
}

async fn put_back(_: Cx<Shop>, mut tx: Tx, order: Order, _: Priced) -> Result<(), Failure> {
    sqlx::query("UPDATE item SET stock = stock + $2 WHERE name = $1")
        .bind(order.item)
        .bind(order.count)
        .execute(&mut *tx)
        .await
        .map_err(Failure::database)?;
    Ok(())
}

async fn charge(cx: Cx<Shop>, it: Priced) -> Result<Payment, Failure> {
    let (id, key) = (cx.execution_id(), cx.idempotency_key());
    cx.bank.charge(id, key, &it.order.card, it.cents).await
}

async fn pay_back(cx: Cx<Shop>, _: Priced, paid: Payment) -> Result<(), Failure> {
    cx.bank.pay_back(&paid.payment).await
}

/// The list of the warehouse.
async fn pass_on(cx: Cx<Shop>, mut tx: Tx, _: Payment) -> Result<(), Failure> {
    let order: Order = cx
        .input()
        .map_err(|error| Failure::refused(error.to_string()))?;
    sqlx::query("INSERT INTO to_pack (id, item, count, address) VALUES ($1, $2, $3, $4)")
        .bind(cx.execution_id())
        .bind(order.item)
        .bind(order.count)
        .bind(order.address)
        .execute(&mut *tx)
        .await
        .map_err(Failure::database)?;
    Ok(())
}

async fn take_off(tx: &mut Tx, id: &str) -> Result<(), Failure> {
    sqlx::query("DELETE FROM to_pack WHERE id = $1")
        .bind(id)
        .execute(&mut **tx)
        .await
        .map_err(Failure::database)?;
    Ok(())
}

async fn call_back(cx: Cx<Shop>, mut tx: Tx, _: Payment, (): ()) -> Result<(), Failure> {
    take_off(&mut tx, cx.execution_id()).await
}

async fn finish(
    cx: Cx<Shop>,
    mut tx: Tx,
    ((), word): ((), Option<Answer<Word>>),
) -> Result<Parcel, Failure> {
    let parcel = match word.map(|word| word.value) {
        Some(Word::Sent(parcel)) => parcel,
        Some(Word::CalledOff) => return Err(Failure::refused(CALLED_OFF)),
        None => return Err(Failure::refused("nobody has sent it in time")),
    };
    take_off(&mut tx, cx.execution_id()).await?;
    Ok(parcel)
}

pub(crate) fn order(bank_attempts: u32) -> Workflow<Shop, Order, Parcel> {
    let database = Retry::attempts(5).doubling(SECOND / 10, 5 * SECOND);
    Flow::new("order")
        .step_tx("reserve", reserve)
        .retry(database)
        .undo_tx(put_back)
        .step("charge", charge)
        // The bank does the same only once for a key.
        .repeatable()
        .retry(Retry::attempts(bank_attempts).doubling(SECOND, 60 * SECOND))
        .timeout(15 * SECOND)
        .undo_repeatable(pay_back)
        .step_tx("pass-on", pass_on)
        .retry(database)
        .undo_tx(call_back)
        .wait_for(&WORD, 3 * DAY)
        .step_tx("finish", finish)
        .retry(database)
        .build()
}

/// What is old goes, with the addresses in it.
async fn delete(cx: Cx<Shop>, (): ()) -> Result<u64, Failure> {
    let mut gone = 0;
    for workflow in ["order", "tidy", "trouble"] {
        let deleted = cx.client.purge(workflow, KEPT).await;
        gone += deleted.map_err(|error| Failure::temporary(error.to_string()))?;
    }
    Ok(gone)
}

fn tidy() -> Workflow<Shop, (), u64> {
    Flow::new("tidy")
        .step("delete", delete)
        .repeatable()
        .retry(Retry::attempts(5).doubling(60 * SECOND, 3600 * SECOND))
        .timeout(600 * SECOND)
        .build()
}

/// Whoever is told of errors in the log hears of it. A card that was declined is no trouble:
/// the customer knows it, and nothing is left to do.
async fn say(_: Cx<Shop>, it: Trouble) -> Result<(), Failure> {
    let reason = it.reason.unwrap_or_default();
    if it.state == "held" {
        tracing::error!(
            execution = it.execution,
            reason,
            "an order waits for a person"
        );
    } else {
        tracing::info!(execution = it.execution, reason, "an order has failed");
    }
    Ok(())
}

fn trouble() -> Workflow<Shop, Trouble, ()> {
    Flow::new("trouble").step("say", say).repeatable().build()
}

pub(crate) fn flows(bank_attempts: u32) -> Flows<Shop> {
    let nightly = Schedule::cron("tidy", "10 3 * * *", "Asia/Seoul");
    Flows::new()
        .with(order(bank_attempts))
        .with(tidy())
        .schedule(nightly, &tidy(), |_| ())
        .on_trouble(trouble())
}
