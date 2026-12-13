//! M435 U6 (O2): `PersistenceStore::list_open` on the built-in stores. The
//! traces are made by real executions with one lost acknowledgement each.
//! PostgreSQL and Redis run when their URLs are set (ignored otherwise):
//!   RANVIER_LIST_OPEN_POSTGRES_URL, RANVIER_LIST_OPEN_REDIS_URL

use ranvier_core::{Bus, Outcome, Transition};
use ranvier_runtime::persistence::*;
use ranvier_runtime::{Axon, ExecutionReport};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct AddOne;
#[async_trait::async_trait]
impl Transition<u32, u32> for AddOne {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
        Outcome::Next(input + 1)
    }
}

/// Lists open traces from inside a running execution, through the Bus handle
/// (the runtime's observed wrapper), and stores the trace ids it saw.
#[derive(Clone)]
struct ListFromInside(Arc<Mutex<Option<Vec<String>>>>);
#[async_trait::async_trait]
impl Transition<u32, u32> for ListFromInside {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: u32, _: &(), bus: &mut Bus) -> Outcome<u32, String> {
        let store = bus.read::<PersistenceHandle>().unwrap().store();
        let page = store.list_open(OpenTraceQuery::new()).await.unwrap();
        *self.0.lock().unwrap() = Some(page.traces.into_iter().map(|t| t.trace_id).collect());
        Outcome::Next(input)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Lose {
    Nothing,
    Intent,
    Result,
    Complete,
}

struct Lossy {
    inner: Arc<dyn PersistenceStore>,
    lose: Mutex<Lose>,
}

impl Lossy {
    fn take(&self, when: Lose) -> bool {
        let mut lose = self.lose.lock().unwrap();
        let hit = *lose == when;
        if hit {
            *lose = Lose::Nothing;
        }
        hit
    }
}

#[async_trait::async_trait]
impl PersistenceStore for Lossy {
    async fn append(&self, envelope: PersistenceEnvelope) -> anyhow::Result<()> {
        let kind = match envelope.event_type {
            PersistenceEventType::Intent => Lose::Intent,
            PersistenceEventType::Result => Lose::Result,
            _ => Lose::Nothing,
        };
        if kind != Lose::Nothing && self.take(kind) {
            anyhow::bail!("lost acknowledgement");
        }
        self.inner.append(envelope).await
    }
    async fn load(&self, trace_id: &str) -> anyhow::Result<Option<PersistedTrace>> {
        self.inner.load(trace_id).await
    }
    async fn resume(&self, trace_id: &str, step: u64) -> anyhow::Result<ResumeCursor> {
        self.inner.resume(trace_id, step).await
    }
    async fn complete(&self, trace_id: &str, completion: CompletionState) -> anyhow::Result<()> {
        if self.take(Lose::Complete) {
            anyhow::bail!("lost acknowledgement");
        }
        self.inner.complete(trace_id, completion).await
    }
    async fn save_intervention(
        &self,
        trace_id: &str,
        intervention: Intervention,
    ) -> anyhow::Result<()> {
        self.inner.save_intervention(trace_id, intervention).await
    }
}

async fn run(
    store: &Arc<dyn PersistenceStore>,
    axon: &Axon<u32, u32, String>,
    id: &str,
    lose: Lose,
) {
    let lossy: Arc<dyn PersistenceStore> = Arc::new(Lossy {
        inner: store.clone(),
        lose: Mutex::new(lose),
    });
    let mut bus = Bus::new();
    bus.insert(PersistenceTraceId::new(id));
    bus.insert(PersistenceHandle::from_arc(lossy));
    let report = axon.execute(1, &(), &mut bus).await;
    let ok = match lose {
        Lose::Nothing => matches!(report, ExecutionReport::Recorded { .. }),
        Lose::Intent => matches!(report, ExecutionReport::BlockedBeforeEffect { .. }),
        Lose::Result | Lose::Complete => matches!(report, ExecutionReport::Unconfirmed { .. }),
    };
    assert!(ok, "{id}: unexpected report {report:?}");
}

fn ids(page: &OpenTracePage) -> Vec<&str> {
    page.traces.iter().map(|t| t.trace_id.as_str()).collect()
}

/// The shared scenario; `ns` keeps trace ids unique per run on shared backends.
async fn scenario(store: Arc<dyn PersistenceStore>, ns: &str) {
    let orders = Axon::<u32, u32, String>::new(&format!("orders-{ns}")).then(AddOne);
    let billing = Axon::<u32, u32, String>::new(&format!("billing-{ns}")).then(AddOne);
    let id = |name: &str| format!("{ns}-{name}");
    run(&store, &orders, &id("a-done"), Lose::Nothing).await;
    run(&store, &orders, &id("b-entry"), Lose::Intent).await;
    run(&store, &orders, &id("c-pending"), Lose::Result).await;
    run(&store, &orders, &id("d-terminal"), Lose::Complete).await;
    run(&store, &billing, &id("e-pending"), Lose::Result).await;

    // Everything open, in trace-id order; the completed trace is excluded.
    let circuit = format!("orders-{ns}");
    let page = store
        .list_open(OpenTraceQuery::new().with_circuit(&circuit))
        .await
        .unwrap();
    assert_eq!(
        ids(&page),
        [id("b-entry"), id("c-pending"), id("d-terminal")]
    );
    assert_eq!(page.next_cursor, None);
    let reasons: Vec<_> = page.traces.iter().map(|t| t.reason).collect();
    assert_eq!(
        reasons,
        [
            OpenReason::Open,
            OpenReason::PendingIntent,
            OpenReason::TerminalWithoutCompletion
        ]
    );
    assert_eq!(page.traces[1].pending_step, Some(1));
    assert!(
        page.traces
            .iter()
            .all(|t| t.circuit == circuit && t.last_event_ms.is_some() && t.revision > 0)
    );

    // Paging by two.
    let first = store
        .list_open(OpenTraceQuery::new().with_circuit(&circuit).with_limit(2))
        .await
        .unwrap();
    assert_eq!(ids(&first), [id("b-entry"), id("c-pending")]);
    let cursor = first.next_cursor.clone().expect("second page");
    let second = store
        .list_open(
            OpenTraceQuery::new()
                .with_circuit(&circuit)
                .with_limit(2)
                .with_cursor(cursor),
        )
        .await
        .unwrap();
    assert_eq!(ids(&second), [id("d-terminal")]);
    assert_eq!(second.next_cursor, None);

    // Age filter: nothing is a minute old yet.
    let aged = store
        .list_open(
            OpenTraceQuery::new()
                .with_circuit(&circuit)
                .with_older_than_ms(60_000),
        )
        .await
        .unwrap();
    assert!(aged.traces.is_empty());

    // The other circuit.
    let billing_page = store
        .list_open(OpenTraceQuery::new().with_circuit(format!("billing-{ns}")))
        .await
        .unwrap();
    assert_eq!(ids(&billing_page), [id("e-pending")]);

    // Through the observed handle inside an execution: same list, not "unsupported".
    let seen = Arc::new(Mutex::new(None));
    let lister =
        Axon::<u32, u32, String>::new(&format!("lister-{ns}")).then(ListFromInside(seen.clone()));
    let mut bus = Bus::new();
    bus.insert(PersistenceTraceId::new(id("z-lister")));
    bus.insert(PersistenceHandle::from_arc(store.clone()));
    let _ = lister.execute(1, &(), &mut bus).await;
    let seen = seen
        .lock()
        .unwrap()
        .clone()
        .expect("listed inside the execution");
    for expected in [
        id("b-entry"),
        id("c-pending"),
        id("d-terminal"),
        id("e-pending"),
    ] {
        assert!(seen.contains(&expected), "{expected} missing from {seen:?}");
    }
    assert!(!seen.contains(&id("a-done")));
}

#[tokio::test]
async fn in_memory_lists_open_traces() {
    scenario(Arc::new(InMemoryPersistenceStore::new()), "mem").await;
}

#[tokio::test]
async fn custom_store_without_list_open_reports_unsupported() {
    let store = Lossy {
        inner: Arc::new(InMemoryPersistenceStore::new()),
        lose: Mutex::new(Lose::Nothing),
    };
    let error = store.list_open(OpenTraceQuery::new()).await.unwrap_err();
    assert!(error.downcast_ref::<ListOpenUnsupported>().is_some());
}

#[test]
fn limit_is_clamped() {
    assert_eq!(OpenTraceQuery::new().effective_limit(), 50);
    assert_eq!(OpenTraceQuery::new().with_limit(0).effective_limit(), 1);
    assert_eq!(
        OpenTraceQuery::new().with_limit(10_000).effective_limit(),
        500
    );
}

#[cfg(feature = "persistence-postgres")]
#[tokio::test]
#[ignore = "needs RANVIER_LIST_OPEN_POSTGRES_URL"]
async fn postgres_lists_open_traces() {
    let url = std::env::var("RANVIER_LIST_OPEN_POSTGRES_URL").expect("isolated database URL");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await
        .unwrap();
    let prefix = format!("lo_{}", uuid::Uuid::new_v4().simple());
    let store = PostgresPersistenceStore::with_table_prefix(pool, &prefix);
    store.ensure_schema().await.unwrap();
    scenario(Arc::new(store), &prefix).await;
}

#[cfg(feature = "persistence-redis")]
#[tokio::test]
#[ignore = "needs RANVIER_LIST_OPEN_REDIS_URL"]
async fn redis_lists_open_traces() {
    let url = std::env::var("RANVIER_LIST_OPEN_REDIS_URL").expect("isolated Redis URL");
    let client = redis::Client::open(url).unwrap();
    let manager = redis::aio::ConnectionManager::new(client).await.unwrap();
    let prefix = format!("lo:{}", uuid::Uuid::new_v4().simple());
    let store = RedisPersistenceStore::with_prefix(manager, &prefix);
    store.ensure_schema().await.unwrap();
    scenario(Arc::new(store), "redis").await;
}
