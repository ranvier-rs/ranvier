//! Telling somebody that an execution has failed or waits for a person.

use crate::caller::{Actor, Caller};
use crate::client::{Client, StartError};
use crate::machine::plan::Plan;
use crate::machine::record::{Record, Started};
use crate::machine::wait::belonging;
use crate::store::{self, Appended, Beside, Loaded, Result, Store, StoreError, Troubled};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// What has happened to an execution: the input of the workflow that tells of
/// it, see [`Flows::on_trouble`](crate::Flows::on_trouble).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Trouble {
    /// The id of the execution.
    pub execution: String,
    /// The name of its workflow.
    pub workflow: String,
    /// The tenant it belongs to.
    pub tenant: Option<String>,
    /// `failed` or `held`, or what became of it since.
    pub state: String,
    /// The address of the step it is about.
    pub step: Option<String>,
    /// Why it failed, or waits.
    pub reason: Option<String>,
}

/// Whether an execution tells of the trouble of another one, or belongs to one
/// that does. Its own is told to nobody: that would never end.
pub(crate) fn is_alert(started: &Started) -> bool {
    started.caller.subject == Actor::library("trouble").subject
}

/// Starts the workflow for this trouble. Nothing happens if somebody has done
/// that already.
pub(crate) async fn tell<S: Store>(
    store: &S,
    plan: &Arc<Plan>,
    Troubled { id, number }: Troubled,
) -> Result<()> {
    let Some(loaded) = store.load(None, &id).await? else {
        return Ok(());
    };
    let Loaded {
        workflow,
        head,
        records,
        ..
    } = loaded;
    let Some(Record::Started(started)) = records.into_iter().next() else {
        return Err(StoreError::Corrupt("it has no start".into()));
    };
    let mut caller = Caller::new(Actor::library("trouble").subject);
    caller.tenant.clone_from(&started.caller.tenant);
    let alert = format!("{}-trouble-{number}", belonging(&id, &started.key));
    let trouble = Trouble {
        execution: id.clone(),
        workflow,
        tenant: started.caller.tenant,
        state: head.phase.word().to_owned(),
        step: head.step,
        reason: head.reason,
    };
    let client = Client::new(store.clone()).by(caller);
    let new = client.prepare_any(plan, &alert, &trouble).await;
    let mut new = new.map_err(|error| match error {
        StartError::Store(error) => error,
        error => StoreError::Corrupt(error.to_string()),
    })?;
    // It is about what is there already, also in a store that takes nothing new.
    new.birth.belongs = true;
    let mut change = new.change();
    change.beside.push(Beside::Told { id, number });
    match store::write(store, None, &change).await? {
        Appended::Written | Appended::Changed(_) => Ok(()),
        Appended::NotSealed => Err(StoreError::CodecRequired),
        _ => Err(StoreError::Unavailable),
    }
}
