//! What every store has to do: the rules of `docs/spec/store.md`, for any store.
//! None of this waits: who is dead or late depends on the time that is given.

use super::rival::{Flaw, Rival, rival};
use crate::caller::{Actor, Caller};
use crate::client::Client;
use crate::flow::{Flow, node};
use crate::json::Json;
use crate::look::Filter;
use crate::machine::plan::Plan;
use crate::machine::record::{End, Record, Request, Started, Time};
use crate::machine::view::Phase;
use crate::mode::Mode;
use crate::schedule::{Advance, Missed, Overlap, Rule};
use crate::step::{Cx, Failure};
use crate::store::backend::Backend;
use crate::store::{
    Appended, Beside, Call, Change, Changed, Loaded, MemoryStore, Position, Shelf, ShelfStore,
    ShelfTransaction, Store, StoreError,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinSet;
use tokio::time::timeout;
use uuid::Uuid;

const HOUR: Duration = Duration::from_secs(3600);
/// Every runner is alive if it takes so long to die, and dead if it takes no
/// time.
const DEAD: Duration = Duration::ZERO;

fn plan(name: &'static str, version: &'static str) -> Arc<Plan> {
    async fn step(_: Cx<()>, value: u32) -> Result<u32, Failure> {
        Ok(value)
    }
    let flow = Flow::<(), u32, u32, u32, node::Start>::new(name);
    flow.version(version).step("a", step).build().plan
}

fn kim() -> Actor {
    Caller::new("kim").actor()
}

/// The first write of an execution.
fn birth(id: &str, plan: &Arc<Plan>) -> Change {
    let started = Started {
        plan: plan.fingerprint(),
        input: Json::of(&1).unwrap(),
        key: format!("key of {id}"),
        sealed_by: None,
        caller: Caller::new("park"),
        trace: None,
        parent: None,
        restarts: None,
    };
    crate::client::Prepared {
        id: id.to_owned(),
        started,
        birth: crate::store::Birth {
            plan: plan.clone(),
            belongs: false,
        },
        seal: None,
    }
    .change()
}

fn started(change: &mut Change) -> &mut Started {
    match &mut change.records[0] {
        Record::Started(started) => started,
        other => panic!("{other:?}"),
    }
}

/// One that a step of `parent` has started.
fn child(id: &str, parent: &str, plan: &Arc<Plan>) -> Change {
    let mut change = birth(id, plan);
    started(&mut change).parent = Some(parent.to_owned());
    change.birth.as_mut().unwrap().belongs = true;
    change
}

async fn load<S: Store>(store: &S, id: &str) -> Loaded {
    store.load(None, id).await.unwrap().expect(id)
}

/// Writes it, without a transaction.
async fn writes<S: Store>(store: &S, change: &Change) -> &'static str {
    match store.append(None, change).await {
        Ok(Appended::Written) => "written",
        Ok(Appended::Changed(_)) => "changed",
        Ok(Appended::NotAccepting) => "not accepting",
        Ok(Appended::NotSealed) => "not sealed",
        Ok(Appended::RolledBack { .. }) => "rolled back",
        Ok(Appended::Escaped) => "escaped",
        Err(StoreError::Corrupt(_)) => "corrupt",
        Err(error) => panic!("{error}"),
    }
}

/// The next write of an execution that is there.
async fn next<S: Store>(store: &S, id: &str, records: Vec<Record>) -> Change {
    Change::of(load(store, id).await, records, Call::Nobody)
}

fn succeeded(step: &str) -> Record {
    Record::Succeeded {
        step: step.to_owned(),
        value: Json::of("a\0b \u{1f600} \"\\").unwrap(),
    }
}

/// It ends.
async fn end<S: Store>(store: &S, id: &str) -> Change {
    let value = Json::of(&2).unwrap();
    let mut change = next(store, id, vec![Record::Ended(End::Completed { value })]).await;
    change.head.phase = Phase::Completed;
    change.head.wake_at = None;
    change.head.owner = None;
    change
}

pub(crate) async fn all_or_nothing<S: Store>(store: &S) {
    let plan = plan("w", "1");
    let nobody = Change {
        birth: None,
        ..birth("e", &plan)
    };
    assert_eq!(writes(store, &nobody).await, "changed", "nobody is there");
    let first = birth("e", &plan);
    assert_eq!(writes(store, &first).await, "written");
    assert_eq!(load(store, "e").await.revision, 1);
    assert_eq!(writes(store, &first).await, "changed", "it is there");
    assert!(store.is_written("e", first.write).await.unwrap());
    let other = Uuid::new_v4();
    assert!(!store.is_written("e", other).await.unwrap());
    assert!(!store.is_written("x", first.write).await.unwrap());

    // Of many that were decided on the same revision, one is done.
    let mut changes = Vec::new();
    for number in 0..10 {
        let mut change = next(store, "e", vec![succeeded(&format!("s{number}"))]).await;
        change.head.reason = Some(format!("s{number}"));
        changes.push(change);
    }
    let mut all = JoinSet::new();
    for change in changes {
        let store = store.clone();
        all.spawn(async move { (writes(&store, &change).await, change) });
    }
    let all = all.join_all().await;
    let written: Vec<_> = all.iter().filter(|(how, _)| *how == "written").collect();
    let [(_, one)] = &written[..] else {
        panic!("{}", written.len())
    };
    let loaded = load(store, "e").await;
    assert_eq!((loaded.revision, loaded.records.len()), (2, 2));
    assert_eq!(loaded.records[1], one.records[0]);
    assert_eq!(loaded.head, one.head);
    for (_, change) in &all {
        let is_there = store.is_written("e", change.write).await.unwrap();
        assert_eq!(is_there, change.write == one.write);
    }
}

pub(crate) async fn what_was_written<S: Store>(store: &S) {
    let plan = plan("w", "1");
    assert!(store.load(None, "e").await.unwrap().is_none());
    let mut first = birth("e", &plan);
    started(&mut first).caller.tenant = Some("red".into());
    writes(store, &first).await;
    let records = vec![
        succeeded("a"),
        Record::Requested {
            what: Request::Pause,
            by: kim(),
        },
        succeeded("b"),
    ];
    let mut change = next(store, "e", records.clone()).await;
    let position = Position {
        value: Json::of(&"\0").unwrap(),
        attempt: 3,
        count: 1 << 40,
    };
    change.head.positions.insert("l/x/a".into(), position);
    change.head.phase = Phase::Held;
    change.head.step = Some("b".into());
    change.head.reason = Some("nobody \u{1f600} knows".into());
    change.head.stands = true;
    change.head.owner = Some(Uuid::new_v4());
    change.head.wake_at = Some(Time(4_102_444_800_123));
    assert_eq!(writes(store, &change).await, "written");
    let loaded = load(store, "e").await;
    assert_eq!((loaded.id.as_str(), loaded.workflow.as_str()), ("e", "w"));
    assert_eq!(loaded.head, change.head);
    let all: Vec<_> = first.records.iter().chain(&records).cloned().collect();
    assert_eq!(loaded.records, all);
    let (begun, last, ended) = loaded.times;
    assert!(begun <= last && ended.is_none());
    let times = store.times("e").await.unwrap();
    assert_eq!(times.len(), 4);
    assert!(times.is_sorted());

    // Whoever reads meanwhile sees one moment.
    let one = birth("moments", &plan);
    writes(store, &one).await;
    let write = async {
        for _ in 0..20 {
            let mut change = next(store, "moments", vec![succeeded("a")]).await;
            change.head.step = Some(change.expect.to_string());
            writes(store, &change).await;
        }
    };
    let look = async {
        loop {
            let seen = load(store, "moments").await;
            assert_eq!(seen.records.len() as u64, seen.revision);
            if let Some(step) = seen.head.step {
                assert_eq!(step, (seen.revision - 1).to_string());
            }
            if seen.revision == 21 {
                break;
            }
            tokio::task::yield_now().await;
        }
    };
    tokio::join!(write, look);

    // Without a new record there is a new revision.
    let mut quiet = next(store, "e", Vec::new()).await;
    quiet.head.wake_at = None;
    writes(store, &quiet).await;
    let loaded = load(store, "e").await;
    assert_eq!((loaded.revision, loaded.records.len()), (3, 4));
    assert_eq!(loaded.head.wake_at, None);

    // The end is that of the first write after which it has ended.
    assert!(store.ends(None, &["e".into()]).await.unwrap().is_empty());
    let last = end(store, "e").await;
    writes(store, &last).await;
    let ended = load(store, "e").await.times.2;
    assert!(ended.is_some());
    let ends = store.ends(None, &["x".into(), "e".into()]).await.unwrap();
    let [found] = &ends[..] else {
        panic!("{ends:?}")
    };
    assert_eq!((found.id.as_str(), found.number), ("e", 5));
    assert_eq!(found.key, "key of e");
    assert_eq!(found.record, last.records[0]);
    let late = Record::Late {
        step: "a".into(),
        undo: false,
        attempt: 1,
        answer: "succeeded".into(),
    };
    writes(store, &next(store, "e", vec![late]).await).await;
    assert_eq!(load(store, "e").await.times.2, ended);
    assert!(store.times("x").await.unwrap().is_empty());
}

pub(crate) async fn what_belongs_together<S: Store>(store: &S) {
    let plan = plan("w", "1");
    writes(store, &birth("parent", &plan)).await;
    writes(store, &birth("other", &plan)).await;
    let revision = async |id: &str| load(store, id).await.revision;

    // A child, and a request for another one.
    let mut change = next(store, "parent", vec![succeeded("a")]).await;
    change
        .beside
        .push(Beside::Start(Box::new(child("child", "parent", &plan))));
    change.beside.push(Beside::Cancel {
        id: "other".into(),
        by: kim(),
    });
    assert_eq!(writes(store, &change).await, "written");
    assert_eq!(revision("child").await, 1);
    let other = load(store, "other").await;
    let request = Record::Requested {
        what: Request::Cancel,
        by: kim(),
    };
    assert_eq!(other.revision, 2);
    assert_eq!(other.records[1], request);
    assert_eq!(
        (other.head.wake_at, other.head.stands),
        (Some(Time::AT_ONCE), false)
    );
    // It may see the child first.
    let again = writes(store, &change).await;
    assert!(["changed", "corrupt"].contains(&again), "{again}");
    assert_eq!(revision("other").await, 2, "nothing beside it either");
    let mut change = next(store, "parent", vec![succeeded("b")]).await;
    let twin = Beside::Start(Box::new(child("child", "parent", &plan)));
    change.beside.push(twin);
    assert_eq!(writes(store, &change).await, "corrupt");
    assert_eq!((revision("child").await, revision("parent").await), (1, 2));

    // The end of a child is the moment for its parent.
    let mut waits = next(store, "parent", Vec::new()).await;
    (waits.head.wake_at, waits.head.stands) = (None, true);
    writes(store, &waits).await;
    let mut last = end(store, "child").await;
    last.wakes = Some("parent".into());
    writes(store, &last).await;
    let parent = load(store, "parent").await;
    assert_eq!((parent.revision, parent.records.len()), (4, 2));
    assert_eq!(
        (parent.head.wake_at, parent.head.stands),
        (Some(Time::AT_ONCE), false)
    );

    // What has ended does not hear a request, and is not woken.
    writes(store, &end(store, "parent").await).await;
    let mut change = next(store, "other", Vec::new()).await;
    change.beside.push(Beside::Cancel {
        id: "parent".into(),
        by: kim(),
    });
    change.wakes = Some("parent".into());
    assert_eq!(writes(store, &change).await, "written");
    assert_eq!(revision("parent").await, 5);

    // A note in one that has ended, if nobody was faster.
    let again = async |id: &str| {
        let note = next(store, "parent", vec![succeeded("note")]).await;
        let mut change = birth(id, &plan);
        change.beside.push(Beside::Note(Box::new(note)));
        change
    };
    let (one, two) = (again("one").await, again("two").await);
    assert_eq!(writes(store, &one).await, "written");
    assert_eq!(writes(store, &two).await, "changed");
    assert!(store.load(None, "two").await.unwrap().is_none());
    assert_eq!(revision("parent").await, 6);
}

pub(crate) async fn what_it_takes<S: Store>(store: &S) {
    let plan = plan("w", "1");
    let client = Client::new(store.clone());
    writes(store, &birth("e", &plan)).await;
    for mode in [Mode::Draining, Mode::Stopped] {
        client.set_mode(mode, "why").await.unwrap();
        assert_eq!(store.mode().await.unwrap().mode, mode);
        let id = format!("{mode:?}");
        assert_eq!(writes(store, &birth(&id, &plan)).await, "not accepting");
        assert!(store.load(None, &id).await.unwrap().is_none());
        // What belongs to one that is there.
        assert_eq!(writes(store, &child(&id, "e", &plan)).await, "written");
        let change = next(store, "e", vec![succeeded("a")]).await;
        assert_eq!(writes(store, &change).await, "written");
    }
    client.set_mode(Mode::Open, "why").await.unwrap();
    let setting = store.mode().await.unwrap();
    assert_eq!(setting.reason.as_deref(), Some("why"));
    assert!(setting.at.is_some() && setting.by.is_some());
    assert!(!setting.requires_encryption);

    assert!(store.require_encryption().await.unwrap());
    assert!(store.mode().await.unwrap().requires_encryption);
    assert_eq!(writes(store, &birth("open", &plan)).await, "not sealed");
    assert_eq!(writes(store, &child("part", "e", &plan)).await, "written");
    let mut sealed = birth("sealed", &plan);
    started(&mut sealed).sealed_by = Some("one".into());
    assert_eq!(writes(store, &sealed).await, "written");
}

/// Who can go on with what: the ids, until there is nothing more. Nothing is
/// claimed twice as long as the first hold lives.
async fn claimed<S: Store>(store: &S, runner: Uuid, dead_after: Duration) -> Vec<String> {
    let (mut ids, mut holds) = (Vec::new(), Vec::new());
    while let Some((loaded, hold)) = store.claim(runner, dead_after, &[]).await.unwrap() {
        ids.push(loaded.id);
        holds.push(hold);
    }
    for hold in holds {
        assert!(store.roll_back(hold).await.unwrap());
    }
    ids
}

pub(crate) async fn who_goes_on_with_it<S: Store>(store: &S) {
    let (own, foreign) = (plan("w", "1"), plan("other", "1"));
    let runner = Uuid::new_v4();
    let at = async |id: &str, plan, time: Option<i64>| {
        let mut change = birth(id, plan);
        change.head.wake_at = time.map(Time);
        writes(store, &change).await;
    };
    at("newer", &own, Some(2_000)).await;
    at("oldest", &own, Some(1_000)).await;
    at("later", &own, Some(4_102_444_800_000)).await;
    at("never", &own, None).await;
    at("foreign", &foreign, Some(1)).await;
    at("ended", &own, Some(1)).await;
    writes(store, &end(store, "ended").await).await;
    assert!(claimed(store, runner, HOUR).await.is_empty(), "who is it?");
    let plans = std::slice::from_ref(&own);
    store.register(runner, "one", plans, &[]).await.unwrap();
    // The one that has waited longest comes first. A claim that nothing is
    // written with leaves nothing behind.
    for _ in 0..2 {
        assert_eq!(claimed(store, runner, HOUR).await, ["oldest", "newer"]);
    }
    let except = ["oldest".to_owned()];
    let found = store.claim(runner, HOUR, &except).await.unwrap();
    let (loaded, hold) = found.unwrap();
    assert_eq!(loaded.id, "newer");
    assert_eq!(loaded.records.len(), 1);

    // With the first write it belongs to the runner.
    let mut change = Change::of(loaded, vec![succeeded("a")], Call::Nobody);
    change.head.owner = Some(runner);
    let appended = store.append(Some(hold), &change).await.unwrap();
    assert!(matches!(appended, Appended::Written));
    assert_eq!(claimed(store, runner, HOUR).await, ["oldest"]);
    // Until it dies.
    let other = Uuid::new_v4();
    store.register(other, "two", plans, &[]).await.unwrap();
    assert_eq!(claimed(store, other, DEAD).await, ["oldest", "newer"]);

    // A write that comes too late leaves the claim as it is.
    let (mut loaded, hold) = store.claim(runner, HOUR, &[]).await.unwrap().unwrap();
    loaded.revision = 7;
    let change = Change::of(loaded, Vec::new(), Call::Nobody);
    match store.append(Some(hold), &change).await.unwrap() {
        Appended::Changed(Some(hold)) => {
            assert!(claimed(store, other, HOUR).await.is_empty());
            store.roll_back(hold).await.unwrap();
        }
        _ => panic!("it fits"),
    }
    assert_eq!(claimed(store, other, HOUR).await, ["oldest"]);

    let client = Client::new(store.clone());
    client.set_mode(Mode::Stopped, "why").await.unwrap();
    assert!(claimed(store, other, DEAD).await.is_empty());
}

pub(crate) async fn a_sign_of_life<S: Store>(store: &S) {
    let own = plan("w", "1");
    let runner = Uuid::new_v4();
    assert!(store.beat(runner).await.unwrap().is_none());
    let plans = std::slice::from_ref(&own);
    store.register(runner, "one", plans, &[]).await.unwrap();
    let beat = store.beat(runner).await.unwrap().unwrap();
    assert_eq!((beat.owned, beat.mode), (Vec::new(), Mode::Open));
    for id in ["e", "f"] {
        let mut change = birth(id, &own);
        change.head.owner = Some(runner);
        writes(store, &change).await;
    }
    writes(store, &next(store, "f", vec![succeeded("a")]).await).await;
    let mut beat = store.beat(runner).await.unwrap().unwrap();
    beat.owned.sort();
    assert_eq!(beat.owned, [("e".to_owned(), 1), ("f".to_owned(), 2)]);
    let begun = load(store, "f").await.times.0;
    assert!((beat.now.0 - begun.0).abs() < 60_000, "the same clock");

    // Whoever is gone is dead at once.
    let other = Uuid::new_v4();
    store.register(other, "two", plans, &[]).await.unwrap();
    let signs = store.runners(HOUR).await.unwrap();
    let names: Vec<_> = signs.iter().map(|sign| &*sign.name).collect();
    assert_eq!(names, ["one", "two"]);
    assert_eq!(signs[0].plans, [own.fingerprint()]);
    assert!((signs[0].seen_at - beat.now.0).abs() < 60_000);
    assert!(store.runners(DEAD).await.unwrap().is_empty());
    assert!(claimed(store, other, HOUR).await.is_empty());
    store.leave(runner).await.unwrap();
    assert!(store.beat(runner).await.unwrap().is_none());
    assert_eq!(store.runners(HOUR).await.unwrap().len(), 1);
    let mut free = claimed(store, other, HOUR).await;
    free.sort();
    assert_eq!(free, ["e", "f"]);
}

pub(crate) async fn another_definition<S: Store>(store: &S) {
    let (one, two) = (plan("w", "1"), plan("w", "2"));
    let stranger = async |runner, dead_after, ignored_for| {
        let found = store.claim_stranger(runner, dead_after, ignored_for, &[]);
        let found = found.await.unwrap()?;
        store.roll_back(found.hold).await.unwrap();
        Some((found.loaded.id, found.is_later))
    };
    let (old, new, strange) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    store
        .register(old, "old", std::slice::from_ref(&one), &[])
        .await
        .unwrap();
    writes(store, &birth("e", &one)).await;
    store
        .register(new, "new", std::slice::from_ref(&two), &[])
        .await
        .unwrap();
    store
        .register(strange, "strange", &[plan("other", "1")], &[])
        .await
        .unwrap();
    // As long as somebody lives who has the definition, it is theirs.
    assert_eq!(stranger(new, HOUR, HOUR).await, None);
    store.leave(old).await.unwrap();
    let later = Some(("e".to_owned(), true));
    assert_eq!(stranger(new, HOUR, HOUR).await, later);
    assert_eq!(stranger(strange, HOUR, DEAD).await, None);
    let except = ["e".to_owned()];
    let found = store.claim_stranger(new, HOUR, HOUR, &except).await;
    assert!(found.unwrap().is_none());

    // One that was offered earlier comes only if nobody cares.
    writes(store, &birth("f", &two)).await;
    let late = Change {
        head: crate::store::Head {
            wake_at: None,
            ..load(store, "e").await.head
        },
        ..next(store, "e", Vec::new()).await
    };
    writes(store, &late).await;
    store.leave(new).await.unwrap();
    store
        .register(old, "old", std::slice::from_ref(&one), &[])
        .await
        .unwrap();
    assert_eq!(stranger(old, HOUR, HOUR).await, None);
    let earlier = Some(("f".to_owned(), false));
    assert_eq!(stranger(old, HOUR, DEAD).await, earlier);

    // What is preferred is the latest.
    let (own, other) = (one.fingerprint(), two.fingerprint());
    assert!(!store.is_later(&own, &other).await.unwrap());
    assert!(store.is_later(&other, &own).await.unwrap());
    assert!(store.is_later("unknown", &own).await.unwrap());
    store.prefer(&one).await.unwrap();
    assert!(store.is_later(&own, &other).await.unwrap());
    assert_eq!(
        stranger(old, HOUR, HOUR).await,
        Some(("f".to_owned(), true))
    );
    let known = store.plan(None, &own).await.unwrap();
    assert_eq!(known.as_ref(), Some(&one));
    assert!(store.plan(None, "unknown").await.unwrap().is_none());

    let client = Client::new(store.clone());
    client.set_mode(Mode::Stopped, "why").await.unwrap();
    assert_eq!(stranger(old, HOUR, DEAD).await, None);
}

pub(crate) async fn what_it_tells<S: Store>(store: &S) {
    let plan = plan("w", "1");
    writes(store, &birth("parent", &plan)).await;
    writes(store, &birth("child", &plan)).await;
    let mut changes = store.changes();
    let mut heard = async |wanted: &str| {
        let hears = async {
            loop {
                match changes.recv().await.unwrap() {
                    Changed::One {
                        id,
                        revision,
                        calls,
                    } => {
                        let heard = format!("{id} {revision} {calls:?}");
                        if heard == wanted {
                            return;
                        }
                    }
                    // It listens only now: it tells so, and tells the rest.
                    Changed::Anything if wanted == "anything" => return,
                    Changed::Anything => {}
                }
            }
        };
        let hears = timeout(Duration::from_secs(10), hears).await;
        hears.unwrap_or_else(|_| panic!("nothing of {wanted}"));
    };
    // A store that has to connect first may miss what comes before.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut last = end(store, "child").await;
    (last.calls, last.wakes) = (Call::Waiters, Some("parent".into()));
    writes(store, &last).await;
    heard("parent 2 Runners").await;
    writes(store, &birth("next", &plan)).await;
    heard("next 1 Runners").await;
    let client = Client::new(store.clone());
    client.set_mode(Mode::Draining, "why").await.unwrap();
    heard("anything").await;
}

pub(crate) async fn what_there_is<S: Store>(store: &S) {
    let (own, other) = (plan("w", "1"), plan("other", "1"));
    for (id, plan, tenant) in [
        ("a", &own, Some("red")),
        ("b", &other, Some("red")),
        ("c", &own, None),
        ("d", &own, Some("blue")),
    ] {
        let mut change = birth(id, plan);
        started(&mut change).caller.tenant = tenant.map(Into::into);
        writes(store, &change).await;
    }
    writes(store, &child("d-1", "d", &other)).await;
    writes(store, &end(store, "c").await).await;
    let all = || Filter {
        limit: 100,
        ..Filter::default()
    };
    let ids = async |filter: Filter, tenant: Option<&str>| {
        let list = store.list(&filter, tenant).await.unwrap();
        list.into_iter().map(|it| it.id).collect::<Vec<_>>()
    };
    let named = |name: &str| Some(name.to_owned());
    for (filter, tenant, expected) in [
        (all(), None, vec!["a", "b", "c", "d", "d-1"]),
        (all(), Some("red"), vec!["a", "b"]),
        (Filter { limit: 2, ..all() }, None, vec!["a", "b"]),
        (
            Filter {
                after: "b".into(),
                ..all()
            },
            None,
            vec!["c", "d", "d-1"],
        ),
        (
            Filter {
                workflow: named("w"),
                ..all()
            },
            None,
            vec!["a", "c", "d"],
        ),
        (
            Filter {
                tenant: named("blue"),
                ..all()
            },
            None,
            vec!["d"],
        ),
        (
            Filter {
                tenant: named("blue"),
                ..all()
            },
            Some("red"),
            vec![],
        ),
        (
            Filter {
                parent: named("d"),
                ..all()
            },
            None,
            vec!["d-1"],
        ),
        (
            Filter {
                unfinished: true,
                ..all()
            },
            None,
            vec!["a", "b", "d", "d-1"],
        ),
        (
            Filter {
                state: Some(Phase::Completed),
                ..all()
            },
            None,
            vec!["c"],
        ),
        (
            Filter {
                unchanged_for: Some(HOUR),
                ..all()
            },
            None,
            vec![],
        ),
        (
            Filter {
                unchanged_for: Some(DEAD),
                ..all()
            },
            None,
            vec!["a", "b", "c", "d", "d-1"],
        ),
    ] {
        assert_eq!(ids(filter.clone(), tenant).await, expected, "{filter:?}");
    }

    // What nobody has told of, since somebody is there to tell.
    let troubled = async |after: &str| {
        let list = store.troubled("tell", after).await.unwrap();
        let list = list.into_iter().map(|it| (it.id, it.number));
        list.collect::<Vec<_>>()
    };
    let trouble = async |id: &str| {
        let mut change = next(store, id, Vec::new()).await;
        change.troubles = true;
        writes(store, &change).await;
    };
    trouble("b").await;
    assert!(troubled("").await.is_empty(), "nobody would tell");
    tokio::time::sleep(Duration::from_millis(5)).await;
    let tell = plan("tell", "1");
    store
        .register(Uuid::new_v4(), "one", std::slice::from_ref(&tell), &[])
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    // Something else is written to it.
    let change = next(store, "b", Vec::new()).await;
    writes(store, &change).await;
    assert!(troubled("").await.is_empty(), "that was before");
    for id in ["a", "a", "d"] {
        trouble(id).await;
    }
    assert_eq!(
        troubled("").await,
        [("a".to_owned(), 2), ("d".to_owned(), 1)]
    );
    assert_eq!(troubled("a").await, [("d".to_owned(), 1)]);
    let tells = |id: &str| {
        let mut change = birth(id, &tell);
        let told = Beside::Told {
            id: "a".into(),
            number: 2,
        };
        change.beside.push(told);
        change
    };
    assert_eq!(writes(store, &tells("t-1")).await, "written");
    assert_eq!(writes(store, &tells("t-2")).await, "changed", "told");
    assert!(store.load(None, "t-2").await.unwrap().is_none());
    assert_eq!(troubled("").await, [("d".to_owned(), 1)]);
}

pub(crate) async fn what_is_deleted<S: Store>(store: &S) {
    let plan = plan("w", "1");
    for id in ["a", "b", "c", "open"] {
        writes(store, &birth(id, &plan)).await;
    }
    // Only one of them has a child that has not ended.
    for (id, parent) in [("a-1", "a"), ("a-2", "a-1"), ("b-1", "b")] {
        writes(store, &child(id, parent, &plan)).await;
    }
    let mut red = birth("red", &plan);
    started(&mut red).caller.tenant = Some("red".into());
    writes(store, &red).await;
    for id in ["a", "a-1", "a-2", "b", "c", "red"] {
        writes(store, &end(store, id).await).await;
    }
    let late = Record::Late {
        step: "a".into(),
        undo: false,
        attempt: 1,
        answer: "succeeded".into(),
    };
    writes(store, &next(store, "c", vec![late]).await).await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    let purge = async |older_than, tenant| {
        let (mut after, mut gone) = (String::new(), 0);
        while let Some((last, count)) = store.purge("w", older_than, tenant, &after).await.unwrap()
        {
            assert!(last > after, "it comes to an end");
            (after, gone) = (last, gone + count);
        }
        gone
    };
    assert_eq!(purge(HOUR, None).await, 0);
    assert_eq!(purge(DEAD, Some("red")).await, 1);
    assert_eq!(purge(DEAD, None).await, 3);
    for (id, stays) in [
        ("a", false),
        ("a-1", false),
        ("a-2", false),
        ("b", true),
        ("b-1", true),
        ("c", true),
        ("open", true),
        ("red", false),
    ] {
        let is_there = store.load(None, id).await.unwrap().is_some();
        assert_eq!(is_there, stays, "{id}");
    }
    assert_eq!(writes(store, &birth("a", &plan)).await, "written");
    assert_eq!(load(store, "a").await.records.len(), 1, "it is a new one");
}

fn schedule() -> Advance {
    let rule = Rule {
        cron: "0 3 * * *".into(),
        zone: "UTC".into(),
        overlap: Overlap::Skip,
        missed: Missed::Last,
        tenant: Some("red".into()),
    };
    Advance {
        name: "s".into(),
        workflow: "w".into(),
        rule,
        fingerprint: "one".into(),
        before: None,
        next: Time(1_000),
        last: None,
        skips: false,
    }
}

pub(crate) async fn one_schedule<S: Store>(store: &S) {
    assert_eq!(store.set_schedule(&schedule()).await, Ok(true));
}

pub(crate) async fn schedules<S: Store>(store: &S) {
    let plan = plan("w", "1");
    let first = schedule();
    let rule = first.rule.clone();
    let only = async |dead_after| {
        let mut all = store.schedules(dead_after).await.unwrap();
        assert_eq!(all.len(), 1);
        all.remove(0)
    };
    assert_eq!(store.set_schedule(&first).await, Ok(true));
    assert_eq!(store.set_schedule(&first).await, Ok(false));
    let entry = only(HOUR).await;
    assert_eq!((entry.name.as_str(), entry.workflow.as_str()), ("s", "w"));
    assert_eq!((entry.rule, entry.fingerprint.as_str()), (rule, "one"));
    assert_eq!((entry.next, entry.last), (Some(Time(1_000)), None));
    assert!(!entry.held && !entry.has_runner && !entry.is_running);

    // A start and the next time are one write.
    let on = |from: i64, to: i64, skips: bool| Advance {
        before: Some(("one".into(), Some(Time(from)))),
        next: Time(to),
        last: (!skips).then(|| format!("e{from}")),
        skips,
        ..first.clone()
    };
    let start = |id: &str, advance| {
        let mut change = birth(id, &plan);
        change.beside.push(Beside::Advance(Box::new(advance)));
        change
    };
    let starts = start("e1000", on(1_000, 2_000, false));
    assert_eq!(writes(store, &starts).await, "written");
    let late = start("late", on(1_000, 2_000, false));
    assert_eq!(writes(store, &late).await, "changed");
    assert!(store.load(None, "late").await.unwrap().is_none());
    assert_eq!(store.set_schedule(&on(2_000, 3_000, true)).await, Ok(true));
    let entry = only(HOUR).await;
    assert_eq!((entry.next, entry.skipped), (Some(Time(3_000)), 1));
    assert_eq!(entry.last.as_deref(), Some("e1000"), "it stays");
    assert!(entry.is_running);
    writes(store, &end(store, "e1000").await).await;
    assert!(!only(HOUR).await.is_running);

    // Somebody holds it, and lets it go.
    assert_eq!(store.hold_schedule("x", &kim(), None).await, Ok(false));
    assert_eq!(store.hold_schedule("s", &kim(), None).await, Ok(true));
    let next = only(HOUR).await.next;
    assert_eq!(next, Some(Time(3_000)), "nobody has held it");
    assert_eq!(
        store.hold_schedule("s", &kim(), Some("why")).await,
        Ok(true)
    );
    let entry = only(HOUR).await;
    assert!(entry.held);
    assert_eq!(entry.next, Some(Time(3_000)));
    assert_eq!(
        (entry.by, entry.reason.as_deref()),
        (Some(kim()), Some("why"))
    );
    assert_eq!(store.set_schedule(&on(3_000, 4_000, true)).await, Ok(false));
    let held = start("held", on(3_000, 4_000, false));
    assert_eq!(writes(store, &held).await, "changed");
    assert_eq!(store.hold_schedule("s", &kim(), None).await, Ok(true));
    let entry = only(HOUR).await;
    assert_eq!((entry.held, entry.next, entry.reason), (false, None, None));

    let runner = Uuid::new_v4();
    let rules = ["one".to_owned()];
    store.register(runner, "one", &[], &rules).await.unwrap();
    assert!(only(HOUR).await.has_runner);
    assert!(!only(DEAD).await.has_runner);
    assert_eq!(store.delete_schedule("s", HOUR).await, Ok(false));
    store.leave(runner).await.unwrap();
    assert_eq!(store.delete_schedule("s", HOUR).await, Ok(true));
    assert_eq!(store.delete_schedule("s", HOUR).await, Ok(false));
    assert!(store.schedules(HOUR).await.unwrap().is_empty());
}

/// The others are in the tests of the store with a database.
macro_rules! in_memory {
    ($test:ident) => {
        $test(&MemoryStore::new()).await;
        $test(&rival()).await;
    };
}

#[tokio::test(start_paused = true)]
async fn sto_001_all_or_nothing() {
    in_memory!(all_or_nothing);
}

#[tokio::test(start_paused = true)]
async fn sto_002_what_was_written() {
    in_memory!(what_was_written);
}

#[tokio::test(start_paused = true)]
async fn sto_003_what_belongs_together() {
    in_memory!(what_belongs_together);
}

#[tokio::test(start_paused = true)]
async fn sto_004_what_it_takes() {
    in_memory!(what_it_takes);
}

#[tokio::test(start_paused = true)]
async fn sto_005_who_goes_on_with_it() {
    in_memory!(who_goes_on_with_it);
}

#[tokio::test(start_paused = true)]
async fn sto_006_a_sign_of_life() {
    in_memory!(a_sign_of_life);
}

#[tokio::test(start_paused = true)]
async fn sto_007_another_definition() {
    in_memory!(another_definition);
}

#[tokio::test(start_paused = true)]
async fn sto_008_what_it_tells() {
    in_memory!(what_it_tells);
}

#[tokio::test(start_paused = true)]
async fn sto_009_what_there_is() {
    in_memory!(what_there_is);
}

#[tokio::test(start_paused = true)]
async fn sto_010_what_is_deleted() {
    in_memory!(what_is_deleted);
}

#[tokio::test(start_paused = true)]
async fn sto_011_schedules() {
    in_memory!(schedules);
}

/// Each process has a store of its own on the same shelf.
#[tokio::test(start_paused = true)]
async fn sto_013_several_processes_with_one_shelf() {
    let shelf = Rival::default();
    let one = ShelfStore::on(shelf.clone());
    let other = ShelfStore::on(shelf.clone());
    let plan = plan("w", "1");
    writes(&one, &birth("e", &plan)).await;
    let mut claims = Vec::new();
    for store in [&one, &other] {
        let runner = Uuid::new_v4();
        let plans = std::slice::from_ref(&plan);
        store.register(runner, "one", plans, &[]).await.unwrap();
        let (loaded, hold) = store.claim(runner, HOUR, &[]).await.unwrap().unwrap();
        let mut change = Change::of(loaded, vec![succeeded("a")], Call::Nobody);
        change.head.owner = Some(runner);
        claims.push((store, hold, change));
    }
    // Both were about to go on with it.
    let mut written = Vec::new();
    for (store, hold, change) in claims {
        written.push(store.append(Some(hold), &change).await.unwrap());
    }
    assert!(matches!(
        written[..],
        [Appended::Written, Appended::Changed(Some(_))]
    ));
    assert_eq!(load(&other, "e").await.records.len(), 2);
    assert_eq!(one.runners(HOUR).await.unwrap().len(), 2);

    // Another version has written in another way.
    for (format, found) in [("2", 2), ("new", -1)] {
        let mut texts = shelf.begin(true).await.unwrap();
        texts.put("format", Some(format)).await.unwrap();
        texts.commit().await.unwrap();
        let new = ShelfStore::on(shelf.clone());
        let unknown = StoreError::Format { found };
        assert_eq!(new.load(None, "e").await.unwrap_err(), unknown);
        let start = new.append(None, &birth("f", &plan)).await;
        assert_eq!(start.err(), Some(unknown));
    }
    let mut texts = shelf.begin(false).await.unwrap();
    assert_eq!(texts.get("execution/f").await.unwrap(), None);
}

#[tokio::test(start_paused = true)]
async fn sto_013_a_shelf_that_does_not_answer() {
    for flaw in [Flaw::Busy, Flaw::Gone, Flaw::Silent] {
        let store = ShelfStore::on(Rival::with(flaw));
        let start = store.append(None, &birth("e", &plan("w", "1"))).await;
        assert_eq!(start.err(), Some(StoreError::Unavailable), "{flaw:?}");
        assert!(store.load(None, "e").await.unwrap().is_none());
    }
}

/// One of them has a clock that is wrong. Who is dead is the same all the same.
#[tokio::test(start_paused = true)]
async fn sto_013_processes_with_other_clocks() {
    const AFTER: Duration = Duration::from_secs(30);
    for wrong in [-600_000, 0, 600_000] {
        let shelf = Rival::default();
        let one = ShelfStore::on(shelf.clone()).ahead(0);
        let other = ShelfStore::on(shelf).ahead(wrong);
        let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
        let plan = plan("w", "1");
        let plans = std::slice::from_ref(&plan);
        one.register(first, "one", plans, &[]).await.unwrap();
        other.register(second, "other", plans, &[]).await.unwrap();
        writes(&one, &birth("e", &plan)).await;
        let (loaded, hold) = one.claim(first, AFTER, &[]).await.unwrap().unwrap();
        let mut change = Change::of(loaded, vec![succeeded("a")], Call::Nobody);
        change.head.owner = Some(first);
        let written = one.append(Some(hold), &change).await.unwrap();
        assert!(matches!(written, Appended::Written));
        for _ in 0..5 {
            assert!(claimed(&other, second, AFTER).await.is_empty(), "{wrong}");
            assert_eq!(other.runners(AFTER).await.unwrap().len(), 2, "{wrong}");
            tokio::time::sleep(AFTER * 2 / 3).await;
            one.beat(first).await.unwrap().unwrap();
            other.beat(second).await.unwrap().unwrap();
        }
        assert!(claimed(&other, second, AFTER).await.is_empty(), "{wrong}");
        tokio::time::sleep(AFTER - Duration::from_secs(1)).await;
        assert!(claimed(&other, second, AFTER).await.is_empty(), "{wrong}");
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(claimed(&other, second, AFTER).await, ["e"], "{wrong}");
    }
}

#[tokio::test(start_paused = true)]
async fn sto_013_two_who_delete_at_the_same_time() {
    let shelf = Rival::default();
    let one = ShelfStore::on(shelf.clone());
    let other = ShelfStore::on(shelf);
    let plan = plan("w", "1");
    for root in 0..20 {
        let (root, part) = (format!("e{root:02}"), format!("e{root:02}-1"));
        writes(&one, &birth(&root, &plan)).await;
        writes(&one, &child(&part, &root, &plan)).await;
        writes(&one, &end(&one, &part).await).await;
        writes(&one, &end(&one, &root).await).await;
    }
    writes(&one, &birth("open", &plan)).await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    let purge = async |store: ShelfStore<Rival>| Client::new(store).purge("w", DEAD).await.unwrap();
    let (a, b) = tokio::join!(purge(one.clone()), purge(other));
    assert_eq!(a + b, 40, "{a} and {b}");
    assert_eq!(one.count().await, 1);
}

/// Whoever died is not asked for work, but is in the shelf until somebody else comes a day later.
#[tokio::test(start_paused = true)]
async fn sto_013_runners_that_never_left() {
    let store = rival();
    let names = async || {
        let runners = store.runners(100 * 24 * HOUR).await.unwrap();
        let names = runners.into_iter().map(|runner| runner.name);
        names.collect::<Vec<_>>()
    };
    // One that begins looks at those whose ids are after its own.
    let ids = [3, 2, 1].map(Uuid::from_u128);
    store.register(ids[0], "a", &[], &[]).await.unwrap();
    tokio::time::sleep(23 * HOUR).await;
    store.register(ids[1], "b", &[], &[]).await.unwrap();
    assert_eq!(names().await, ["a", "b"]);
    tokio::time::sleep(2 * HOUR).await;
    store.register(ids[2], "c", &[], &[]).await.unwrap();
    assert_eq!(names().await, ["b", "c"]);
}

/// It waits a little longer each time, and never for long.
#[tokio::test(start_paused = true)]
async fn sto_013_somebody_is_in_the_way_for_a_while() {
    let store = ShelfStore::on(Rival::with(Flaw::Crowded));
    let begun = tokio::time::Instant::now();
    let plan = plan("w", "1");
    assert_eq!(writes(&store, &birth("e", &plan)).await, "written");
    assert!(begun.elapsed() < Duration::from_secs(1));
}

/// More than it looks at in one go.
#[tokio::test(start_paused = true)]
async fn sto_013_many_executions() {
    let store = MemoryStore::new();
    let plan = plan("w", "1");
    let ids: Vec<_> = (0..1_100).map(|number| format!("e{number:04}")).collect();
    for id in &ids {
        writes(&store, &birth(id, &plan)).await;
    }
    let list = async |after: &str, limit| {
        let filter = Filter {
            workflow: Some("w".into()),
            after: after.to_owned(),
            limit,
            ..Filter::default()
        };
        let found = store.list(&filter, None).await.unwrap();
        found.into_iter().map(|its| its.id).collect::<Vec<_>>()
    };
    for (from, limit) in [(0, 999), (0, 1_000), (0, 1_050), (0, 2_000), (29, 1_010)] {
        let after = if from == 0 { "" } else { &ids[from - 1] };
        let to = ids.len().min(from + limit);
        assert_eq!(list(after, limit).await, ids[from..to], "{from} {limit}");
    }

    // Others have trouble with the first ones.
    let runner = Uuid::new_v4();
    let plans = std::slice::from_ref(&plan);
    store.register(runner, "one", plans, &[]).await.unwrap();
    for many in [99, 100, 101, 200, 1_099] {
        let claimed = store.claim(runner, HOUR, &ids[..many]).await.unwrap();
        assert!(!ids[..many].contains(&claimed.expect("there are more").0.id));
    }
    assert!(store.claim(runner, HOUR, &ids).await.unwrap().is_none());
}
