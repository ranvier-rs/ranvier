//! Business workflows of several steps. What happened is in a journal, finished steps are
//! undone if a later one is refused, and an execution that cannot safely go on by itself
//! says how far it got and waits for a person.
//!
//! ```
//! use ranvier::{Client, Cx, End, Failure, Flow, Flows, MemoryStore, Outcome, Runner, Workflow};
//!
//! struct Shop;
//!
//! async fn reserve(_: Cx<Shop>, item: String) -> Result<String, Failure> {
//!     Ok(item)
//! }
//! async fn put_back(_: Cx<Shop>, _: String, item: String) -> Result<(), Failure> {
//!     println!("the {item} is back in the stock");
//!     Ok(())
//! }
//! async fn charge(_: Cx<Shop>, item: String) -> Result<u32, Failure> {
//!     match item.as_str() {
//!         "book" => Ok(1),
//!         // Nothing has happened, and nothing will. After a request without an answer this
//!         // would be `Failure::unknown`, and a person would be asked.
//!         _ => Err(Failure::refused("the card was declined")),
//!     }
//! }
//!
//! fn order() -> Workflow<Shop, String, u32> {
//!     Flow::new("order")
//!         .step("reserve", reserve)
//!         .undo(put_back)
//!         .step("charge", charge)
//!         .build()
//! }
//!
//! # tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
//! let client = Client::new(MemoryStore::new());
//! let runner = Runner::new(&client, Shop, Flows::new().with(order()));
//! let local = runner.local();
//! tokio::spawn(runner.run(std::future::pending()));
//!
//! let outcome = local.run(&order(), "o-1", &"book".to_owned()).await?;
//! assert_eq!(outcome, Outcome::Ended(End::Completed(1)));
//! let outcome = local.run(&order(), "o-2", &"piano".to_owned()).await?;
//! assert!(matches!(outcome, Outcome::Ended(End::Failed { .. })));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! # }).unwrap();
//! ```
//!
//! [Getting started](https://ranvier.studio/start/) goes through a larger one, and the guides
//! there say how to do something. Here is what each thing does exactly:
//!
//! - [`Flow`] puts a [`Workflow`] together of steps, choices, lists, lanes, signals, pauses
//!   and other workflows. A step gets a [`Cx`], and its [`Failure`] says what became of
//!   the effect.
//! - A [`Client`] starts executions, asks about them and decides about them. A [`Runner`]
//!   does their steps.
//! - The journal is in a [`Store`]: [`MemoryStore`], or `PgStore` in your PostgreSQL.
//!
//! # Features
//!
//! None is on if you do not say so.
//!
//! | Feature | What it is for |
//! |---|---|
//! | `postgres` | `PgStore`, and steps with SQL that are done exactly once |
//! | `schedule` | Workflows that start at a time |
//! | `encrypt` | Values in the journal that nobody can read without a key |
//! | `http` | The crate `ranvier-http` as `ranvier::http`, and a `Service` of servers and runners that ends in the right order |
//! | `testing` | Let the process die in every place, and pass the days that a workflow waits |

#[cfg(feature = "http")]
#[doc(inline)]
pub use ranvier_http as http;
/// The version of `sqlx` that the steps with SQL are written with. A new one that
/// does not fit this one comes with a new minor version of Ranvier.
#[cfg(feature = "postgres")]
pub use sqlx;

mod alive;
mod caller;
mod check;
mod client;
mod codec;
#[cfg(feature = "schedule")]
mod cron;
mod flow;
mod json;
#[cfg(feature = "encrypt")]
mod keyring;
mod look;
mod machine;
mod mode;
mod operate;
mod runner;
mod schedule;
#[cfg(feature = "http")]
mod service;
mod signal;
pub mod startup;
mod step;
mod store;
mod stream;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod tooling;
mod trace;
mod trouble;
mod upgrade;

pub use alive::{Alive, Definition};
pub use caller::{Actor, Caller, Delegation, DelegationError};
pub use check::{Misfits, Unfit};
pub use client::{Client, End, Held, Outcome, StartError, Started};
pub use codec::{Cipher, Codec, KeyError, KeyFuture, NewExecution, Place};
#[cfg(feature = "schedule")]
pub use cron::{Schedule, Tick};
pub use flow::{
    Choice, Choosing, Flow, Lane, Lanes, Optional, Refusal, StreamWorkflow, Workflow, node,
};
#[cfg(feature = "encrypt")]
pub use keyring::Keyring;
pub use look::{
    Awaited, Event, Explanation, Filter, List, Offer, Proposal, Prospect, StepState, Summary,
};
pub use machine::plan::Retry;
pub use machine::record::Cause;
pub use machine::view::Phase;
pub use mode::{Mode, Setting};
pub use operate::{ActError, Acted, Action, Decision};
pub use runner::{Flows, Handle, Local, ReplaceError, Runner};
pub use schedule::{Missed, Overlap, Scheduled};
#[cfg(feature = "http")]
pub use service::{Service, ServiceError};
pub use signal::{Answer, Signal, SignalError};
pub use step::{Cx, Data, Failure, Round, Stop};
pub use store::{
    MemoryShelf, MemoryStore, MemoryTransaction, Shelf, ShelfError, ShelfStore, ShelfTransaction,
    Store, StoreError,
};
#[cfg(feature = "postgres")]
pub use store::{PgStore, Tx};
pub use stream::{Disconnected, Items, Running};
pub use trace::Traces;
pub use trouble::Trouble;
pub use upgrade::Upgrade;
