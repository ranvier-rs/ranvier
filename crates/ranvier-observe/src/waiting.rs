//! How many executions wait for a person, and how many for a runner.

use opentelemetry::KeyValue;
use opentelemetry::metrics::Meter;
use ranvier::{Client, Filter, Phase, Store, StoreError};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// More than this are not counted: it is time for somebody to look, whatever the number.
const MOST: usize = 5_000;
/// Work that nobody has begun after this time is late.
const LATE: Duration = Duration::from_secs(60);
pub(crate) const EVERY: Duration = Duration::from_secs(60);

type Counts = BTreeMap<String, u64>;

/// What was counted last, by workflow.
#[derive(Clone, Debug, Default)]
pub(crate) struct Waiting {
    held: Arc<Mutex<Counts>>,
    late: Arc<Mutex<Counts>>,
}

impl Waiting {
    pub(crate) fn new(meter: &Meter) -> Self {
        let all = Self::default();
        let gauge = |name, what, counts: &Arc<Mutex<Counts>>| {
            let counts = counts.clone();
            let gauge = meter.u64_observable_gauge(name).with_description(what);
            _ = gauge
                .with_callback(move |observer| {
                    for (workflow, count) in &*lock(&counts) {
                        observer.observe(*count, &[KeyValue::new("workflow", workflow.clone())]);
                    }
                })
                .build();
        };
        let held = "Executions that wait for a person to decide";
        gauge("ranvier.execution.held", held, &all.held);
        let late = "Executions that no runner has gone on with for a minute";
        gauge("ranvier.execution.late", late, &all.late);
        all
    }

    pub(crate) async fn count<S: Store>(&self, client: &Client<S>) -> Result<(), StoreError> {
        let held = Filter {
            state: Some(Phase::Held),
            ..Filter::default()
        };
        renew(&self.held, tally(client, held).await?);
        let late = Filter {
            state: Some(Phase::Ready),
            unchanged_for: Some(LATE),
            ..Filter::default()
        };
        renew(&self.late, tally(client, late).await?);
        Ok(())
    }
}

fn lock(counts: &Mutex<Counts>) -> std::sync::MutexGuard<'_, Counts> {
    counts.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A workflow that had some has none now, which is not the same as not to know.
fn renew(counts: &Mutex<Counts>, new: Counts) {
    let mut counts = lock(counts);
    counts.values_mut().for_each(|count| *count = 0);
    counts.extend(new);
}

async fn tally<S: Store>(client: &Client<S>, filter: Filter) -> Result<Counts, StoreError> {
    let (mut counts, mut sum) = (Counts::new(), 0);
    let mut filter = Filter {
        unfinished: true,
        limit: 500,
        ..filter
    };
    loop {
        let list = client.list(&filter).await?;
        sum += list.executions.len();
        for execution in list.executions {
            *counts.entry(execution.workflow).or_default() += 1;
        }
        match list.next {
            Some(next) if sum < MOST => filter.after = next,
            Some(_) => {
                tracing::warn!(state = ?filter.state, "there are more than {MOST} executions; only these are counted");
                return Ok(counts);
            }
            None => return Ok(counts),
        }
    }
}
