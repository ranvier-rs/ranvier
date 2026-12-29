//! The runners that are there, and the definitions they have.

use crate::client::Client;
use crate::machine::plan::Plan;
use crate::runner::DEAD_AFTER;
use crate::store::{Store, StoreError};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

/// A runner that is there, see [`Client::runners`].
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Alive {
    /// The host it runs on, and the number of its process.
    pub name: String,
    /// Its last sign of life, in milliseconds since 1970.
    pub seen_at: i64,
    /// Its workflows, in the order of their names.
    pub definitions: Vec<Definition>,
}

/// The definition of a workflow, as it is drawn or compared.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Definition {
    /// The name of the workflow.
    pub workflow: String,
    /// What the application calls this version of it.
    pub version: String,
    /// Another one if a step is another one.
    pub fingerprint: String,
    /// Its steps, as [`tooling`](crate::tooling) writes them.
    pub plan: Value,
}

impl Definition {
    pub(crate) fn of(plan: &Plan) -> Self {
        Self {
            workflow: plan.name.clone(),
            version: plan.version().to_owned(),
            fingerprint: plan.fingerprint(),
            plan: serde_json::to_value(plan).unwrap_or_default(),
        }
    }
}

/// What a store knows of a runner.
#[derive(Clone, Debug)]
pub struct Sign {
    pub(crate) name: String,
    pub(crate) seen_at: i64,
    /// The fingerprints of its definitions.
    pub(crate) plans: Vec<String>,
}

impl<S: Store> Client<S> {
    /// The runners that have given a sign of life within the last 30 seconds, by
    /// their names. A caller of a tenant does not hear the names.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached.
    pub async fn runners(&self) -> Result<Vec<Alive>, StoreError> {
        let is_for_all = self.tenant()?.is_none();
        let mut known = BTreeMap::new();
        let mut all = Vec::new();
        for sign in self.store.runners(DEAD_AFTER).await? {
            let mut definitions = Vec::new();
            for plan in &sign.plans {
                if !known.contains_key(plan) {
                    let found = self.store.plan(None, plan).await?;
                    known.insert(plan.clone(), found.map(|plan| Definition::of(&plan)));
                }
                definitions.extend(known[plan].clone());
            }
            definitions.sort_by(|one, other| one.workflow.cmp(&other.workflow));
            all.push(Alive {
                name: if is_for_all { sign.name } else { String::new() },
                seen_at: sign.seen_at,
                definitions,
            });
        }
        Ok(all)
    }

    /// The definition that an execution goes on with, or has ended with.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached or there is no such execution.
    pub async fn definition(&self, id: &str) -> Result<Definition, StoreError> {
        let plan = self.find(id).await?.head.plan;
        let plan = self.store.plan(None, &plan).await?;
        let plan = plan.ok_or_else(|| StoreError::Corrupt("its definition is missing".into()))?;
        Ok(Definition::of(&plan))
    }
}
