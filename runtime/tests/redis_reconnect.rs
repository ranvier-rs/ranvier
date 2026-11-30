//! M427 closeout: a running Redis trace store across an outage and reconnect.
//!
//! One `RedisPersistenceStore` (one `ConnectionManager`) talks to Redis through a
//! switchable TCP proxy. While the proxy is down every execution must fail
//! closed before its effect, within a bounded time, and write nothing; after the
//! proxy is up again the same store instance must recover and record new
//! executions, and the trace written before the outage must be intact.
//!
//! Run with `RANVIER_ATOMICITY_REDIS_URL`, `RANVIER_ATOMICITY_REDIS_ADDRESS` of a
//! disposable unauthenticated Redis and `--ignored`.
#![cfg(feature = "persistence-redis")]

use anyhow::{Context, Result, ensure};
use ranvier_core::prelude::*;
use ranvier_runtime::{
    Axon, EffectBoundary, ExecutionReport,
    persistence::{
        CompletionState, PersistenceHandle, PersistenceStore, PersistenceTraceId,
        RedisPersistenceStore,
    },
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::{
    io::copy_bidirectional,
    net::{TcpListener, TcpStream, lookup_host},
    sync::watch,
    task::JoinSet,
    time::{Duration, Instant, timeout},
};

/// Forwards bytes while `up` is true. Going down closes every open connection;
/// while down, new connections are accepted and closed at once (refused).
async fn run_switchable_proxy(
    listener: TcpListener,
    backend: std::net::SocketAddr,
    mut up: watch::Receiver<bool>,
) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((mut client, _)) = accepted else { break };
                if !*up.borrow() {
                    drop(client);
                    continue;
                }
                connections.spawn(async move {
                    if let Ok(mut server) = TcpStream::connect(backend).await {
                        let _ = copy_bidirectional(&mut client, &mut server).await;
                    }
                });
            }
            changed = up.changed() => {
                if changed.is_err() {
                    break;
                }
                if !*up.borrow() {
                    connections.abort_all();
                }
            }
            joined = connections.join_next(), if !connections.is_empty() => {
                let _ = joined;
            }
        }
    }
    connections.abort_all();
}

#[derive(Clone)]
struct CountEffect(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl Transition<u32, u32> for CountEffect {
    type Error = String;
    type Resources = ();

    async fn run(&self, input: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Outcome::next(input + 1)
    }
}

async fn execute(
    store: &RedisPersistenceStore,
    effects: &Arc<AtomicUsize>,
    trace_id: &str,
) -> ExecutionReport<Outcome<u32, String>> {
    let axon = Axon::<u32, u32, String, ()>::new("RedisReconnectFixture")
        .then(CountEffect(effects.clone()));
    let mut bus = Bus::new();
    bus.insert(PersistenceHandle::from_store(store.clone()));
    bus.insert(PersistenceTraceId::new(trace_id.to_string()));
    axon.execute(10, &(), &mut bus).await
}

#[tokio::test]
#[ignore = "requires explicitly isolated unauthenticated Redis fixture URL and address"]
async fn redis_store_fails_closed_during_outage_and_recovers_after_reconnect() -> Result<()> {
    timeout(Duration::from_secs(60), async {
        let backend_url = std::env::var("RANVIER_ATOMICITY_REDIS_URL").context("explicit isolated Redis URL required")?;
        ensure!(
            backend_url.starts_with("redis://") && !backend_url.contains('@'),
            "fixture supports only an isolated unauthenticated redis:// endpoint"
        );
        let backend_endpoint =
            std::env::var("RANVIER_ATOMICITY_REDIS_ADDRESS").context("explicit isolated Redis address required")?;
        let backend = lookup_host(&backend_endpoint)
            .await?
            .next()
            .context("isolated Redis address did not resolve")?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let proxy_url = format!("redis://{}", listener.local_addr()?);
        let (up, up_rx) = watch::channel(true);
        let proxy = tokio::spawn(run_switchable_proxy(listener, backend, up_rx));

        let prefix = format!("reconnect_{}", uuid::Uuid::new_v4().simple());
        let manager = redis::aio::ConnectionManager::new(redis::Client::open(proxy_url.as_str())?).await?;
        let store = RedisPersistenceStore::with_prefix(manager, prefix.clone());
        store.ensure_schema().await?;
        let reader_manager = redis::aio::ConnectionManager::new(redis::Client::open(backend_url.as_str())?).await?;
        let reader = RedisPersistenceStore::with_prefix(reader_manager.clone(), prefix.clone());
        let effects = Arc::new(AtomicUsize::new(0));

        // 1. Before the outage: recorded and complete.
        let before = format!("before-{}", uuid::Uuid::new_v4().simple());
        let report = execute(&store, &effects, &before).await;
        ensure!(
            matches!(&report, ExecutionReport::Recorded { result: Outcome::Next(11), .. }),
            "before the outage: {report:?}"
        );
        ensure!(effects.load(Ordering::SeqCst) == 1, "one effect before the outage");

        // 2. Outage: every execution fails closed before the effect, in bounded time.
        up.send(false).context("proxy stopped")?;
        let mut blocked = Vec::new();
        for attempt in 0..3 {
            let trace = format!("during-{attempt}-{}", uuid::Uuid::new_v4().simple());
            let started = Instant::now();
            let report = timeout(Duration::from_secs(15), execute(&store, &effects, &trace))
                .await
                .context("an execution during the outage did not return within 15 s")?;
            ensure!(
                matches!(
                    &report,
                    ExecutionReport::BlockedBeforeEffect { effect: EffectBoundary::NotInvoked, .. }
                ),
                "during the outage (attempt {attempt}): {report:?}"
            );
            if let ExecutionReport::BlockedBeforeEffect { operation, .. } = &report {
                blocked.push(format!("{operation:?}/{}ms", started.elapsed().as_millis()));
            }
            ensure!(reader.load(&trace).await?.is_none(), "an execution during the outage wrote its trace");
        }
        ensure!(effects.load(Ordering::SeqCst) == 1, "no effect ran during the outage");

        // 3. Reconnect: the same store instance records new executions again.
        up.send(true).context("proxy stopped")?;
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut attempts = 0;
        let after = loop {
            attempts += 1;
            let trace = format!("after-{attempts}-{}", uuid::Uuid::new_v4().simple());
            let report = execute(&store, &effects, &trace).await;
            match &report {
                ExecutionReport::Recorded { result: Outcome::Next(11), .. } => break trace,
                // A first command after the outage may still see the broken
                // connection; it must then fail closed like during the outage.
                ExecutionReport::BlockedBeforeEffect { effect: EffectBoundary::NotInvoked, .. }
                    if Instant::now() < deadline =>
                {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                other => anyhow::bail!("after reconnect (attempt {attempts}): {other:?}"),
            }
        };
        ensure!(effects.load(Ordering::SeqCst) == 2, "exactly one more effect after reconnect");

        // 4. Independent reader: both recorded traces are complete and intact.
        for trace in [&before, &after] {
            let stored = reader.load(trace).await?.context("recorded trace missing")?;
            ensure!(stored.completion == Some(CompletionState::Success), "{trace}: completion {:?}", stored.completion);
        }

        // Clean up this run's keys on the shared fixture.
        let mut cleanup = reader_manager.clone();
        let keys: Vec<String> = redis::cmd("KEYS").arg(format!("{prefix}:*")).query_async(&mut cleanup).await?;
        if !keys.is_empty() {
            let _: () = redis::cmd("DEL").arg(&keys).query_async(&mut cleanup).await?;
        }
        proxy.abort();
        println!(
            "REDIS_RECONNECT before=Recorded outage=[{}] effects_during=0 after=Recorded attempts={attempts} PASS",
            blocked.join(",")
        );
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("Redis reconnect fixture must finish within 60 seconds")??;
    Ok(())
}
