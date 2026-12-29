//! The rules of `docs/spec/encryption.md`. Written for any store.
#![cfg(feature = "encrypt")]

use super::tests::{Log, load, run, seconds};
use super::{Flows, Runner};
use crate::caller::Caller;
use crate::client::{Client, End, Outcome, StartError};
use crate::codec::{self, Cipher, Codec, KeyError, KeyFuture, NewExecution};
use crate::flow::{Flow, Workflow, node};
use crate::json::Json;
use crate::keyring::Keyring;
use crate::machine::record::Record;
use crate::machine::view::Phase;
use crate::operate::{ActError, Acted, Action, Decision};
use crate::signal::{Answer, Signal, SignalError};
use crate::step::{Cx, Failure};
use crate::store::backend::Backend;
use crate::store::{Loaded, MemoryStore, Position, Store, StoreError};
use crate::upgrade::Upgrade;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::sleep;

pub(crate) type Text = Workflow<Log, String, String>;
pub(crate) type Begun = Flow<Log, String, String, String, node::Start>;
pub(crate) const ANSWER: Signal<String> = Signal::new("answer");

/// Keys that go away, or are with a service that does not answer.
#[derive(Clone)]
pub(crate) struct Keys(Arc<Mutex<Service>>);

struct Service {
    ring: Keyring,
    answers: Answers,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Answers {
    Well,
    Never,
    WithAnError,
}

impl Keys {
    pub(crate) fn new(ring: Keyring) -> Self {
        let answers = Answers::Well;
        Self(Arc::new(Mutex::new(Service { ring, answers })))
    }

    pub(crate) fn answer(&self, answers: Answers) {
        self.0.lock().unwrap().answers = answers;
    }

    fn have(&self, ring: Keyring) {
        self.0.lock().unwrap().ring = ring;
    }

    async fn ring(&self) -> Result<Keyring, KeyError> {
        let (ring, answers) = {
            let service = self.0.lock().unwrap();
            (service.ring.clone(), service.answers)
        };
        match answers {
            Answers::Well => Ok(ring),
            Answers::Never => std::future::pending().await,
            Answers::WithAnError => Err(KeyError::Unavailable),
        }
    }
}

impl Codec for Keys {
    fn choose<'a>(&'a self, new: &'a NewExecution<'a>) -> KeyFuture<'a, String> {
        Box::pin(async move { self.ring().await?.choose(new).await })
    }
    fn load<'a>(&'a self, key: &'a str) -> KeyFuture<'a, Arc<dyn Cipher>> {
        Box::pin(async move { self.ring().await?.load(key).await })
    }
}

pub(crate) fn ring(name: &str) -> Keyring {
    Keyring::new(name, key(name))
}

fn key(name: &str) -> [u8; 32] {
    [name.as_bytes()[0]; 32]
}

pub(crate) async fn more(_: Cx<Log>, value: String) -> Result<String, Failure> {
    Ok(format!("{value}, more"))
}

async fn both(
    _: Cx<Log>,
    (value, answer): (String, Option<Answer<String>>),
) -> Result<String, Failure> {
    Ok(format!("{value}, {}", answer.unwrap().value))
}

async fn who_knows(_: Cx<Log>, _: String) -> Result<String, Failure> {
    Err(Failure::unknown("no answer"))
}

fn child() -> Text {
    Begun::new("child").step("a", more).build()
}

/// Has a value of every kind but a position.
fn whole() -> Begun {
    Begun::new("whole")
}

fn first() -> Text {
    whole()
        .step("a", more)
        .child("c", &child())
        .wait_for(&ANSWER, seconds(3600))
        .step("b", both)
        .step("u", who_knows)
        .build()
}

fn second() -> Text {
    whole()
        .version("2")
        .upgrade(
            Upgrade::from("1")
                .input(|input: String| Ok::<String, String>(format!("{input}, new")))
                .value("a", |value: String| {
                    Ok::<String, String>(format!("{value}, new"))
                }),
        )
        .step("a", more)
        .child("c", &child())
        .wait_for(&ANSWER, seconds(3600))
        .step("b", both)
        .step("u", who_knows)
        .build()
}

pub(crate) fn flows(workflow: &Text) -> Flows<Log> {
    Flows::new().with(workflow.clone()).with(child())
}

async fn waits<S: Store>(client: &Client<S>, id: &str, phase: Phase) -> Loaded {
    for _ in 0..500 {
        let loaded = load(&client.store, id).await;
        if loaded.head.phase == phase {
            return loaded;
        }
        sleep(Duration::from_millis(20)).await;
    }
    panic!("{id} does not come to {phase:?}");
}

/// Everything that is in the store about an execution, as texts.
fn texts(loaded: &Loaded) -> String {
    let records: Vec<_> = loaded.records.iter().map(|it| it.row().unwrap()).collect();
    let head = &loaded.head;
    let positions = serde_json::to_string(&head.positions).unwrap();
    format!("{records:?} {} {positions}", text(&records))
}

fn text(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value).unwrap()
}

/// `store` has keys. Gives what is in it about the execution and its child.
pub(crate) async fn a_whole_execution<S: Store>(store: &S) -> String {
    let client = Client::new(store.clone());
    let log = Log::default();
    let input = "secret".to_owned();
    client.start(&first(), "e", &input).await.unwrap();
    let running = run(Runner::new(&client, log.clone(), flows(&first())));
    let waiting = async {
        loop {
            let loaded = waits(&client, "e", Phase::Waiting).await;
            if loaded.head.step.as_deref() == Some("answer") {
                return;
            }
            sleep(Duration::from_millis(20)).await;
        }
    };
    waiting.await;
    running.ends().await;
    // Another version goes on with other values.
    let running = run(Runner::new(&client, log, flows(&second())));
    let answer = "the secret answer".to_owned();
    client.signal("e", &ANSWER, &answer).await.unwrap();
    client.signal("e", &ANSWER, &answer).await.unwrap();
    let other = "another secret".to_owned();
    let twice = client.signal("e", &ANSWER, &other).await;
    assert_eq!(twice, Err(SignalError::AlreadyAnswered));
    waits(&client, "e", Phase::Held).await;

    let (kim, lee) = (Caller::new("kim"), Caller::new("lee"));
    let (kim, lee) = (client.by(kim), client.by(lee));
    let decision = Decision::Happened("the secret result".into());
    let step = "u".to_owned();
    let action = Action::Settle { step, decision };
    let seen = kim.explain("e").await.unwrap();
    assert_eq!((seen.unread, seen.offers.len()), (None, 4));
    let revision = seen.summary.revision;
    let proposed = kim.act("e", revision, action.clone(), "I looked").await;
    let revision = revision + 1;
    assert_eq!(proposed, Ok(Acted::Proposed { revision }));
    // Whoever approves sees the value.
    let proposal = lee.explain("e").await.unwrap().proposal.unwrap();
    assert_eq!(proposal.action, action);
    lee.act("e", revision, Action::Approve, "").await.unwrap();
    let end = client.wait(&second(), "e").await.unwrap();
    let result = "the secret result".to_owned();
    assert_eq!(end, Outcome::Ended(End::Completed(result)));
    assert_eq!(client.start(&second(), "e", &input).await, Ok(()));
    let differs = client.start(&second(), "e", &other).await;
    assert_eq!(differs, Err(StartError::InputDiffers));
    running.ends().await;

    let mut loaded = load(store, "e").await;
    let mut child = None;
    for record in &loaded.records {
        if let Record::Began {
            child: Some(id), ..
        } = record
        {
            child = Some(load(store, id).await);
        }
    }
    let child = child.unwrap();
    let written = texts(&loaded) + &texts(&child);
    // What it was is there for whoever has the key.
    codec::open(store, &mut loaded, None).await.unwrap();
    let readable = texts(&loaded);
    for value in [
        r#""input":"secret""#,
        r#""value":"secret, more""#,
        r#""input":"secret, new""#,
        "secret, more, new",
        r#""value":"the secret answer""#,
        r#""happened":{"value":"the secret result"}"#,
        r#""completed":{"value":"the secret result"}"#,
        "secret, more, more, the secret answer",
    ] {
        assert!(readable.contains(value), "{value} in {readable}");
    }
    written
}

#[tokio::test(start_paused = true)]
async fn enc_001_no_value_is_written_as_it_is() {
    let store = MemoryStore::new().codec(ring("one"));
    let written = a_whole_execution(&store).await;
    assert!(!written.contains("secret"), "{written}");
    assert!(written.contains("whole") || written.contains("answer"));

    // A position, and what a stream does with it.
    let stream = Flow::<Log, String, String, String, node::Start>::new("s")
        .stream("items", |_, value: String, items| async move {
            let items: crate::Items<u32, String> = items;
            items.mark(value.clone()).await?;
            items.mark(format!("{value}, twice")).await?;
            sleep(seconds(5)).await;
            Ok::<String, Failure>(value)
        })
        .step("after", |cx: Cx<Log>, value: String| async move {
            assert_eq!(cx.mark::<String>().unwrap().unwrap(), "secret, twice");
            Ok(value)
        })
        .build();
    let client = Client::new(store);
    let known = Flows::new().with_stream(stream.clone());
    let runner = Runner::new(&client, Log::default(), known);
    let local = runner.local();
    let running = run(runner);
    let items = local.open(&stream, "s", &"secret".to_owned()).await;
    let items = items.unwrap();
    sleep(seconds(1)).await;
    let loaded = load(&client.store, "s").await;
    assert_eq!(loaded.head.positions.len(), 1);
    assert!(!texts(&loaded).contains("secret"));
    let outcome = items.outcome().await.unwrap();
    assert_eq!(outcome, Outcome::Ended(End::Completed("secret".into())));
    running.ends().await;
}

fn sealed_by(loaded: &Loaded) -> Option<&str> {
    match &loaded.records[0] {
        Record::Started(started) => started.sealed_by.as_deref(),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn enc_002_an_execution_keeps_its_key() {
    let store = MemoryStore::new();
    let workflow = whole()
        .wait_for(&ANSWER, seconds(3600))
        .step("b", both)
        .child("c", &child())
        .build();
    let secret = "secret".to_owned();
    let of = |store: MemoryStore| Client::new(store);
    let plain = of(store.clone());
    plain.start(&workflow, "plain", &secret).await.unwrap();
    let old = of(store.clone().codec(ring("old")));
    old.start(&workflow, "old", &secret).await.unwrap();

    let new = of(store.codec(ring("new").with("old", key("old"))));
    new.start(&workflow, "new", &secret).await.unwrap();
    let running = run(Runner::new(&new, Log::default(), flows(&workflow)));
    for (id, name) in [("plain", None), ("old", Some("old")), ("new", Some("new"))] {
        new.signal(id, &ANSWER, &secret).await.unwrap();
        let end = new.wait(&workflow, id).await.unwrap();
        let value = "secret, secret, more".to_owned();
        assert_eq!(end, Outcome::Ended(End::Completed(value)), "{id}");
        let loaded = load(&new.store, id).await;
        assert_eq!(sealed_by(&loaded), name);
        assert_eq!(texts(&loaded).contains("secret"), name.is_none());
        let child = loaded.records.iter().find_map(|record| match record {
            Record::Began { child, .. } => child.clone(),
            _ => None,
        });
        let child = load(&new.store, &child.unwrap()).await;
        assert_eq!(sealed_by(&child), name, "as its parent");
    }
    running.ends().await;

    // One key for each tenant.
    let names = |new: &NewExecution<'_>| new.caller.tenant.clone().unwrap_or("all".into());
    let keys = ring("all").with("red", key("red")).chosen_by(names);
    let client = Client::new(MemoryStore::new().codec(keys));
    let mut kim = Caller::new("kim");
    for (tenant, name) in [(Some("red"), Some("red")), (None, Some("all"))] {
        kim.tenant = tenant.map(Into::into);
        let id = name.unwrap();
        let started = client.by(kim.clone()).start(&workflow, id, &secret).await;
        assert_eq!(started, Ok(()));
        assert_eq!(sealed_by(&load(&client.store, id).await), name);
    }
    // Nothing starts with a key that is not there.
    kim.tenant = Some("blue".into());
    let started = client.by(kim).start(&workflow, "b", &secret).await;
    let erased = StartError::Store(StoreError::Erased("blue".into()));
    assert_eq!(started, Err(erased));
}

#[tokio::test(start_paused = true)]
async fn enc_003_an_execution_whose_key_is_gone() {
    let keys = Keys::new(ring("one"));
    let store = MemoryStore::new();
    let client = Client::new(store.clone().codec(keys.clone()));
    let without = Client::new(store);
    let workflow = whole().step("a", more).build();
    let secret = "secret".to_owned();
    for id in ["e", "f"] {
        client.start(&workflow, id, &secret).await.unwrap();
    }
    keys.have(ring("two"));
    for (client, why, error) in [
        (
            &client,
            r#"there is no key "one" any more"#,
            StoreError::Erased("one".into()),
        ),
        (
            &without,
            "the values are encrypted, and there is no codec",
            StoreError::CodecRequired,
        ),
    ] {
        let running = run(Runner::new(client, Log::default(), flows(&workflow)));
        sleep(seconds(65)).await;
        let Outcome::Held(held) = client.wait(&workflow, "e").await.unwrap() else {
            panic!("it goes on without its key");
        };
        assert_eq!(held[0].reason, why);
        let seen = client.explain("e").await.unwrap();
        assert_eq!(seen.unread.as_deref(), Some(why));
        assert_eq!(seen.summary.state, Phase::Held);
        assert_eq!(seen.summary.caller.subject, "ranvier:system");
        assert!(seen.steps.is_empty() && seen.proposal.is_none());
        let offers: Vec<_> = seen.offers.iter().map(|offer| offer.action).collect();
        assert_eq!(offers, ["close"]);
        let action = Action::Settle {
            step: "a".into(),
            decision: Decision::RunAgain,
        };
        let revision = seen.summary.revision;
        let acted = client.act("e", revision, action, "I looked").await;
        assert_eq!(acted, Err(ActError::Store(error.clone())));
        let same = client.start(&workflow, "e", &secret).await;
        if Backend::rules(&client.store).codec.is_some() {
            assert_eq!(same, Err(StartError::Store(error)));
        }
        running.ends().await;
    }
    client.cancel("f").await.unwrap();
    // The key is there again.
    keys.have(ring("two").with("one", key("one")));
    let running = run(Runner::new(&client, Log::default(), flows(&workflow)));
    sleep(seconds(61)).await;
    let end = |id| client.wait(&workflow, id);
    let value = "secret, more".to_owned();
    assert_eq!(end("e").await, Ok(Outcome::Ended(End::Completed(value))));
    assert!(matches!(
        end("f").await,
        Ok(Outcome::Ended(End::Cancelled { .. }))
    ));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn enc_003_a_proposal_that_nobody_can_read() {
    let keys = Keys::new(ring("one"));
    let client = Client::new(MemoryStore::new().codec(keys.clone()));
    let workflow = whole().step("u", who_knows).build();
    client.start(&workflow, "e", &"a".into()).await.unwrap();
    let running = run(Runner::new(&client, Log::default(), flows(&workflow)));
    let revision = waits(&client, "e", Phase::Held).await.revision;
    running.ends().await;
    let action = Action::Settle {
        step: "u".into(),
        decision: Decision::Happened("b".into()),
    };
    let kim = client.by(Caller::new("kim"));
    kim.act("e", revision, action, "I looked").await.unwrap();
    assert!(client.explain("e").await.unwrap().proposal.is_some());
    keys.have(ring("two"));
    // Its value would look as if it were none.
    let seen = client.explain("e").await.unwrap();
    assert!(seen.unread.is_some() && seen.proposal.is_none());
    let lee = client.by(Caller::new("lee"));
    let approved = lee.act("e", revision + 1, Action::Approve, "").await;
    let erased = StoreError::Erased("one".into());
    assert_eq!(approved, Err(ActError::Store(erased)));
    // Without a value there is something to see.
    kim.act("e", revision + 1, Action::Close, "gone")
        .await
        .unwrap();
    let proposal = client.explain("e").await.unwrap().proposal.unwrap();
    assert_eq!(proposal.action, Action::Close);
    lee.act("e", revision + 2, Action::Approve, "")
        .await
        .unwrap();
    waits(&client, "e", Phase::Closed).await;
}

#[tokio::test(start_paused = true)]
async fn enc_004_a_key_service_that_does_not_answer() {
    for answers in [Answers::Never, Answers::WithAnError] {
        let keys = Keys::new(ring("one"));
        let client = Client::new(MemoryStore::new().codec(keys.clone()));
        let workflow = whole().step("a", more).build();
        let secret = "secret".to_owned();
        client.start(&workflow, "e", &secret).await.unwrap();
        keys.answer(answers);
        let running = run(Runner::new(&client, Log::default(), flows(&workflow)));
        let start = client.start(&workflow, "f", &secret).await;
        assert_eq!(start, Err(StartError::Store(StoreError::Unavailable)));
        sleep(seconds(600)).await;
        let loaded = load(&client.store, "e").await;
        assert_eq!(
            (loaded.head.phase, loaded.head.stands),
            (Phase::Ready, false)
        );
        let tries = loaded.revision;
        assert!((40..=130).contains(&tries), "{tries} in ten minutes");
        keys.answer(Answers::Well);
        sleep(seconds(16)).await;
        assert_eq!(load(&client.store, "e").await.head.phase, Phase::Completed);
        running.ends().await;
    }
}

#[tokio::test(start_paused = true)]
async fn enc_005_a_value_opens_only_where_it_was_written() {
    let store = MemoryStore::new().codec(ring("one"));
    let client = Client::new(store.clone());
    let workflow = whole().step("a", more).step("b", more).build();
    let running = run(Runner::new(&client, Log::default(), flows(&workflow)));
    for id in ["e", "f"] {
        client.start(&workflow, id, &"x".to_owned()).await.unwrap();
        client.wait(&workflow, id).await.unwrap();
    }
    running.ends().await;
    let (e, f) = (load(&store, "e").await, load(&store, "f").await);
    let results = |loaded: &mut Loaded| -> Vec<(usize, Json)> {
        let values = loaded.records.iter_mut().enumerate();
        let values = values.flat_map(|(at, record)| {
            let values = record.values().into_iter();
            values
                .map(|(_, _, value)| (at, value.clone()))
                .collect::<Vec<_>>()
        });
        values.collect()
    };
    let put = |loaded: &mut Loaded, at: usize, new: &Json| {
        for (_, _, value) in loaded.records[at].values() {
            *value = new.clone();
        }
    };
    async fn opens(store: &MemoryStore, mut loaded: Loaded) -> bool {
        codec::open(store, &mut loaded, None).await.is_ok()
    }
    assert!(opens(&store, e.clone()).await && opens(&store, f.clone()).await);
    let own = results(&mut e.clone());
    let others = results(&mut f.clone());
    assert_eq!(own.len(), 4, "the input, two results and the end");
    for (index, (at, _)) in own.iter().enumerate() {
        // The same value of another execution.
        let mut moved = e.clone();
        put(&mut moved, *at, &others[index].1);
        assert!(!opens(&store, moved).await);
        // Another value of this one.
        for (_, value) in own.iter().filter(|(other, _)| other != at) {
            let mut moved = e.clone();
            put(&mut moved, *at, value);
            assert!(!opens(&store, moved).await);
        }
        // As it would be without encryption.
        let mut moved = e.clone();
        put(&mut moved, *at, &Json::of("x").unwrap());
        assert!(!opens(&store, moved).await);
    }
    // As the result of another step, or as something else at the same place.
    let mut renamed = e.clone();
    let mut other = e.clone();
    for (at, record) in e.records.iter().enumerate() {
        if let Record::Succeeded { step, value } = record {
            let decision = crate::machine::record::Decision::Happened {
                value: Some(value.clone()),
            };
            renamed.records[at] = Record::Succeeded {
                step: "c".into(),
                value: value.clone(),
            };
            other.records[at] = Record::Settled {
                step: step.clone(),
                undo: false,
                decision,
                by: Caller::new("kim").actor(),
                reason: "why".into(),
                approved_by: None,
            };
        }
    }
    assert!(!opens(&store, renamed).await && !opens(&store, other).await);

    // A position of an earlier round or another attempt.
    let mut readable = e.clone();
    codec::open(&store, &mut readable, None).await.unwrap();
    let seal = readable.seal.unwrap();
    let position = |count, attempt| Position {
        value: Json::of("here").unwrap(),
        attempt,
        count,
    };
    let sealed = |position: Position| {
        let mut positions = [("a".to_owned(), position)].into();
        seal.close_positions(&mut positions);
        positions
    };
    let mut with = e.clone();
    with.head.positions = sealed(position(3, 1));
    assert!(opens(&store, with.clone()).await);
    let (old, again) = (sealed(position(2, 1)), sealed(position(3, 2)));
    for other in [old, again] {
        let mut with = with.clone();
        with.head.positions.get_mut("a").unwrap().value = other["a"].value.clone();
        assert!(!opens(&store, with).await);
    }
}

/// `plain` and `coded` are the same store, without keys and with them.
pub(crate) async fn a_store_that_wants_keys<S: Store>(plain: &S, coded: &S) {
    let (plain, coded) = (Client::new(plain.clone()), Client::new(coded.clone()));
    let workflow = whole()
        .wait_for(&ANSWER, seconds(3600))
        .step("b", both)
        .child("c", &child())
        .build();
    let secret = "secret".to_owned();
    plain.start(&workflow, "before", &secret).await.unwrap();
    assert!(!coded.mode().await.unwrap().requires_encryption);

    let mut kim = Caller::new("kim");
    kim.tenant = Some("red".into());
    let forbidden = coded.by(kim).require_encryption().await;
    assert_eq!(forbidden, Err(ActError::Forbidden));
    let without = plain.require_encryption().await;
    assert!(matches!(without, Err(ActError::NotApplicable(_))));
    plain.start(&workflow, "still", &secret).await.unwrap();
    coded.require_encryption().await.unwrap();
    assert!(plain.mode().await.unwrap().requires_encryption);

    let refused = Err(StartError::CodecRequired);
    assert_eq!(plain.start(&workflow, "after", &secret).await, refused);
    // What is there may be started again.
    assert_eq!(plain.start(&workflow, "before", &secret).await, Ok(()));
    let runner = Runner::new(&plain, Log::default(), flows(&workflow));
    let local = runner.local();
    let running = run(runner);
    let run = local.run(&workflow, "after", &secret).await;
    assert_eq!(run, Err(StartError::CodecRequired));
    // It goes on as it was, with a child.
    plain.signal("before", &ANSWER, &secret).await.unwrap();
    let end = plain.wait(&workflow, "before").await.unwrap();
    let value = "secret, secret, more".to_owned();
    assert_eq!(end, Outcome::Ended(End::Completed(value)));
    running.ends().await;
    assert_eq!(coded.start(&workflow, "after", &secret).await, Ok(()));
    let modes = coded.set_mode(crate::Mode::Open, "why").await;
    assert_eq!(modes, Ok(()));
    assert!(plain.mode().await.unwrap().requires_encryption);
}

#[tokio::test(start_paused = true)]
async fn enc_006_a_store_that_takes_only_what_is_encrypted() {
    let store = MemoryStore::new();
    let coded = store.clone().codec(ring("one"));
    a_store_that_wants_keys(&store, &coded).await;
}

/// These texts are in journals. They were made with OpenSSL, and a test that has
/// to change here is a change of the format.
#[tokio::test]
async fn enc_007_the_texts_of_the_format() {
    let bytes: Vec<u8> = (0..32).collect();
    let keys = Keyring::new("k", bytes.try_into().unwrap());
    let store = MemoryStore::new().codec(keys);
    let client = Client::new(store.clone());
    let workflow = whole().build();
    client.start(&workflow, "e", &String::new()).await.unwrap();
    let mut loaded = load(&store, "e").await;
    codec::open(&store, &mut loaded, None).await.unwrap();
    let seal = loaded.seal.unwrap();
    let seal = seal.of_child("0123456789abcdef0123456789abcdef");
    let value = "AWRlZmdoaWprbG1ub/a9Ybz3gl0F11ERGZDrHACun8iSkZ9wgLp49Q==";
    let mut records = [Record::Succeeded {
        step: "pack/1/charge".into(),
        value: Json::of(value).unwrap(),
    }];
    seal.open_records(2, &mut records).unwrap();
    let [Record::Succeeded { value, .. }] = &records else {
        unreachable!()
    };
    assert_eq!(value.text(), r#"{"a":"한"}"#);
    let value = "AWRlZmdoaWprbG1ub9arMcOl01UsM4A+/DE4xaHgXtdR";
    let position = Position {
        value: Json::of(value).unwrap(),
        attempt: 2,
        count: 7,
    };
    let mut positions = [("move".to_owned(), position)].into();
    seal.open_positions(&mut positions).unwrap();
    assert_eq!(positions["move"].value.text(), "[41]");
    // A nonce is not used twice.
    let mut twice = [records[0].clone(), records[0].clone()];
    for record in &mut twice {
        seal.close_records(2, std::slice::from_mut(record));
    }
    assert_ne!(twice[0], twice[1]);
}
