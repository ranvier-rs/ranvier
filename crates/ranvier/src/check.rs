//! Whether executions can go on with the definitions of a build, before it is
//! deployed.

use crate::client::Client;
use crate::flow::Workflow;
use crate::machine::adopt::Misfit;
use crate::machine::plan::Plan;
use crate::machine::record::Record;
use crate::operate::ActError;
use crate::runner::Flows;
use crate::store::{Loaded, Store, StoreError, read};
use crate::upgrade::take_over;
use serde::Serialize;
use std::fmt;
use std::sync::Arc;

/// What [`Client::check`] has found.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Misfits {
    /// How many executions can go on.
    pub fit: usize,
    /// Those that would wait.
    pub unfit: Vec<Unfit>,
}

/// An execution that cannot go on with a definition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Unfit {
    /// Its id.
    pub execution: String,
    /// The name of its workflow.
    pub workflow: String,
    /// The address of the step that does not fit, or nothing if it is not about
    /// one step.
    pub step: Option<String>,
    /// What does not fit.
    pub reason: String,
}

impl fmt::Display for Unfit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.workflow, self.execution)?;
        if let Some(step) = &self.step {
            write!(f, " at {step}")?;
        }
        write!(f, ": {}", self.reason)
    }
}

impl Misfits {
    fn count(&mut self, loaded: &Loaded, misfit: Option<Misfit>) {
        let Some(misfit) = misfit else {
            self.fit += 1;
            return;
        };
        self.unfit.push(Unfit {
            execution: loaded.id.clone(),
            workflow: loaded.workflow.clone(),
            step: Some(misfit.step).filter(|step| !step.is_empty()),
            reason: misfit.why,
        });
    }
}

/// Asks every execution that has not ended whether it can go on with these
/// definitions. `only` is a workflow that is about to be offered now.
pub(crate) async fn look<S: Store, A>(
    store: &S,
    flows: &Flows<A>,
    only: Option<&str>,
    tenant: Option<&str>,
) -> Result<Misfits, StoreError> {
    let mut misfits = Misfits::default();
    let mut after = String::new();
    loop {
        let ids = store.unfinished(only, &after).await?;
        let Some(last) = ids.last() else {
            return Ok(misfits);
        };
        after.clone_from(last);
        for id in &ids {
            let Some(loaded) = store.load(None, id).await? else {
                continue;
            };
            let is_meant = match loaded.records.first() {
                Some(Record::Started(started)) => {
                    tenant.is_none() || started.caller.tenant.as_deref() == tenant
                }
                _ => tenant.is_none(),
            };
            if !is_meant || loaded.head.phase.has_ended() {
                continue;
            }
            let misfit = match ask(store, flows, &loaded).await {
                Err(StoreError::Unavailable) => return Err(StoreError::Unavailable),
                Err(error) => Some(Misfit::new("", error.to_string())),
                Ok(Err(misfit)) => Some(misfit),
                Ok(Ok(is_later)) if is_later || only.is_some() => None,
                Ok(Ok(_)) => Some(Misfit::new("", NEWER)),
            };
            misfits.count(&loaded, misfit);
        }
    }
}

const NEWER: &str = "its definition is newer, and this one was not preferred";

/// Whether the definition is the same one or was offered later, if it fits.
async fn ask<S: Store, A>(
    store: &S,
    flows: &Flows<A>,
    loaded: &Loaded,
) -> Result<Result<bool, Misfit>, StoreError> {
    let folded = read(store, None, loaded).await?;
    let Some(known) = flows.named(&loaded.workflow) else {
        let why = "there is no workflow with this name";
        return Ok(Err(Misfit::new("", why)));
    };
    let positions = &loaded.head.positions;
    if let Err(misfit) = take_over(known, &folded, positions, store.value_limit()) {
        return Ok(Err(misfit));
    }
    let (own, its) = (known.plan.fingerprint(), folded.plan.fingerprint());
    Ok(Ok(own == its || store.is_later(&own, &its).await?))
}

impl<S: Store> Client<S> {
    /// Whether all executions that have not ended can go on with these
    /// definitions, if they were deployed now. It also reads the values in the
    /// journals that the steps would get next, with the types they have here.
    ///
    /// It writes nothing and does no step, but calls the functions of the
    /// [`upgrades`](crate::Flow::upgrade) and the conditions of choices. An
    /// execution whose workflow is missing here is one that would wait.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached.
    pub async fn check<A>(&self, flows: &Flows<A>) -> Result<Misfits, StoreError> {
        look(&self.store, flows, None, self.caller.tenant.as_deref()).await
    }

    /// Makes this definition the latest one of its workflow, so that executions
    /// that began with a newer one go on with it once no runner has that any
    /// more.
    ///
    /// This is for going back to an older build. The executions of the newer one
    /// wait then, because the shape of a definition does not show whether the
    /// older code understands their values. See with [`check`](Self::check)
    /// whether they fit.
    ///
    /// # Errors
    ///
    /// [`ActError::Forbidden`] for a caller of a tenant and an automated tool.
    pub async fn prefer<A, I, O>(&self, workflow: &Workflow<A, I, O>) -> Result<(), ActError> {
        self.prefer_plan(&workflow.plan).await
    }

    pub(crate) async fn prefer_plan(&self, plan: &Arc<Plan>) -> Result<(), ActError> {
        self.concerns_all()?;
        self.store.prefer(plan).await?;
        let by = &self.caller.subject;
        tracing::info!(workflow = plan.name, by, "a definition was preferred");
        Ok(())
    }
}
