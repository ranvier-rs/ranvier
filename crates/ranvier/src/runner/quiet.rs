//! What the library says to those who look after it.

use super::tests::{Begun, Log, run, seconds};
use super::{Flows, Runner};
use crate::caller::Caller;
use crate::client::Client;
use crate::flow::{Choice, Flow, Workflow};
use crate::json::Json;
use crate::machine::record;
use crate::operate::{Action, Decision};
use crate::step::{Cx, Failure};
use crate::store::backend::Backend;
use crate::store::{Call, Change, MemoryStore};
use serde::{Deserialize, Serialize, Serializer};
use std::cell::RefCell;
use std::fmt::{self, Write};
use std::sync::Once;
use tokio::time::sleep;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

thread_local! {
    /// What was logged on this thread, if somebody listens.
    static HEARD: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// One for the whole process: whether an event is wanted is remembered, and
/// another thread that has no subscriber would say that it is not.
struct Ear;

fn listen() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| tracing::subscriber::set_global_default(Ear).unwrap());
    HEARD.set(Some(String::new()));
}

fn note(text: fmt::Arguments<'_>) {
    HEARD.with_borrow_mut(|heard| {
        if let Some(heard) = heard {
            heard.write_fmt(text).unwrap();
        }
    });
}

impl Visit for Ear {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        note(format_args!("{field}={value:?} "));
    }
}

impl Subscriber for Ear {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, span: &Attributes<'_>) -> Id {
        span.record(&mut Self);
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, values: &Record<'_>) {
        values.record(&mut Self);
    }
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        event.record(&mut Self);
        note(format_args!("\n"));
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

/// A value that says what it is when it cannot be written.
#[derive(Debug, Deserialize)]
struct Mute(u32);

impl Serialize for Mute {
    fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        Err(serde::ser::Error::custom("the secret 7 cannot be written"))
    }
}

#[tokio::test(start_paused = true)]
async fn jrn_007_no_value_is_quoted() {
    listen();
    let client = Client::new(MemoryStore::new()).by(Caller::new("kim"));
    let lee = client.by(Caller::new("lee"));

    // Of another type than the build that runs it thinks.
    let text = |name| -> Workflow<Log, String, u32> {
        Flow::new(name)
            .step("a", async |_, _: String| Ok(1))
            .build()
    };
    let number = Begun::new("number").step("a", async |_, it| Ok(it)).build();
    client
        .start(&text("number"), "read", &"the secret".into())
        .await
        .unwrap();
    let mute = Begun::new("mute")
        .step("a", async |_: Cx<Log>, it| Ok::<_, Failure>(Mute(it)))
        .step("b", async |_: Cx<Log>, it: Mute| Ok::<_, Failure>(it.0))
        .build();
    client.start(&mute, "written", &1).await.unwrap();
    let arm = |name| Begun::new(name).step("b", async |_, it| Ok(it)).build();
    let choice = Choice::when(|_: &u32| panic!("the secret way"), arm("x")).otherwise(arm("y"));
    let chosen = Begun::new("chosen").choose("c", choice).build();
    client.start(&chosen, "chosen", &1).await.unwrap();
    let asks = Begun::new("asks")
        .step("a", async |_: Cx<Log>, _| {
            Err::<u32, _>(Failure::unknown("?"))
        })
        .build();
    client.start(&asks, "asked", &1).await.unwrap();

    // Something that no definition leads to.
    client.start(&asks, "broken", &1).await.unwrap();
    let loaded = client.store.load(None, "broken").await.unwrap().unwrap();
    let stray = record::Record::Succeeded {
        step: "z".into(),
        value: Json::of(&"the secret").unwrap(),
    };
    let mut change = Change::of(loaded, vec![stray], Call::Runners);
    change.head.wake_at = Some(record::Time::AT_ONCE);
    client.store.append(None, &change).await.unwrap();

    let flows = Flows::new().with(number).with(mute).with(chosen).with(asks);
    let running = run(Runner::new(&client, Log::default(), flows));
    sleep(seconds(1)).await;
    let happened = Action::Settle {
        step: "a".into(),
        decision: Decision::Happened("the secret".into()),
    };
    let revision = client.explain("asked").await.unwrap().summary.revision;
    let wrong = client.act("asked", revision, happened, "?").await;
    let mut told = format!("{wrong:?}");
    if let Ok(crate::operate::Acted::Proposed { revision }) = wrong {
        told += &format!(
            "{:?}",
            lee.act("asked", revision, Action::Approve, "").await
        );
    }
    sleep(seconds(100)).await;
    for id in ["read", "written", "chosen", "asked"] {
        let look = client.explain(id).await.unwrap();
        assert_eq!(
            look.summary.state,
            crate::machine::view::Phase::Held,
            "{id}"
        );
        told += &format!("{look:?} {:?}", client.history(id).await.unwrap());
    }
    told += &format!("{:?}", client.explain("broken").await);
    running.ends().await;
    let heard = HEARD.take().unwrap();
    assert!(
        heard.contains("broken") && !heard.contains("secret"),
        "{heard}"
    );
    assert!(!told.contains("secret"), "{told}");
}
