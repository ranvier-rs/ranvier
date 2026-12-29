//! The operations API of Ranvier: people and their tools see over HTTP how executions
//! stand, and decide about those that wait for a person.
//!
//! It runs in the process of the application, on a port of its own that only operators
//! reach:
//!
//! ```no_run
//! use ranvier::http::{Server, terminated};
//! use ranvier::{Client, Flows, MemoryStore, Runner, Service};
//! use ranvier_inspector::{Credentials, Inspector};
//!
//! # async fn serve() -> Result<(), Box<dyn std::error::Error>> {
//! let client = Client::new(MemoryStore::new());
//! let runner = Runner::new(&client, (), Flows::new());
//!
//! let credentials = Credentials::read(&std::fs::read_to_string("operators.json")?)?;
//! let inspector = Inspector::new(&client, credentials).runner(runner.handle());
//! let operations = Server::bind(([0, 0, 0, 0], 9090), inspector)?;
//! Service::new().runner(runner).last(operations).run(terminated()).await?;
//! # Ok(())
//! # }
//! ```
//!
//! Nobody uses it without a credential, whatever the application is started for: see
//! [`Credentials`]. What it answers is described by the file `openapi/v1.json` of this
//! crate.

mod asking;
mod audit;
mod credentials;
mod routes;
mod seen;
#[cfg(test)]
mod tests;

pub use audit::{Asked, Auditor, Look, Proof, Written};
pub use credentials::{Credential, Credentials, CredentialsError};

use audit::AnyAuditor;
use ranvier::startup::{Finding, Reviewed};
use ranvier::{Client, Handle, Misfits, Store, StoreError};
use ranvier_http::Endpoint;
use std::fmt;
use std::pin::Pin;
use std::sync::Arc;

type Checked = Pin<Box<dyn Future<Output = Result<Misfits, StoreError>> + Send>>;

/// The operations API for the executions of a store.
///
/// The [`Server`](ranvier_http::Server) takes it as it is. Give that one the
/// [`tls`](ranvier_http::Server::tls) that the way to the operators needs: whoever hears a
/// request has the token that comes with it.
#[must_use]
pub struct Inspector<S> {
    client: Client<S>,
    credentials: Credentials,
    checks: Vec<Arc<dyn Fn() -> Checked + Send + Sync>>,
    auditor: Option<Arc<dyn AnyAuditor>>,
    metrics: Option<Box<dyn Fn() -> String + Send + Sync>>,
}

impl<S: Store> Inspector<S> {
    /// For the store of this client, and for whoever has one of the credentials.
    pub fn new(client: &Client<S>, credentials: Credentials) -> Self {
        Self {
            client: client.clone(),
            credentials,
            checks: Vec::new(),
            auditor: None,
            metrics: None,
        }
    }

    /// Lets it say which executions this runner cannot go on with. Call it for each runner
    /// of the process.
    pub fn runner<A: Send + Sync + 'static>(mut self, runner: Handle<S, A>) -> Self {
        self.checks.push(Arc::new(move || {
            let runner = runner.clone();
            Box::pin(async move { runner.check().await })
        }));
        self
    }

    /// Writes down who wants to change what, also those who may not, and what came of it. If
    /// that cannot be written, nothing is changed.
    pub fn audited(self, auditor: impl Auditor) -> Self {
        Self {
            auditor: Some(Arc::new(auditor)),
            ..self
        }
    }

    /// What `/metrics` answers, in the text format of Prometheus, such as
    /// `Telemetry::prometheus` of `ranvier-observe`. It is for every credential without a
    /// tenant.
    pub fn metrics(self, metrics: impl Fn() -> String + Send + Sync + 'static) -> Self {
        Self {
            metrics: Some(Box::new(metrics)),
            ..self
        }
    }
}

impl<S: Store> From<Inspector<S>> for Endpoint {
    fn from(inspector: Inspector<S>) -> Self {
        routes::routes().with_state(Arc::new(inspector))
    }
}

/// One credential can approve in the name of others.
impl<S: Store> Reviewed for Inspector<S> {
    fn review(&self) -> Vec<Finding> {
        let what = "a credential can approve in the name of others, so that nothing but the login in front of it makes sure that two people have agreed";
        let found = self.credentials.approve_for_others();
        let found = found.then_some(Finding::new("delegated-approval", what));
        found.into_iter().collect()
    }
}

impl<S> fmt::Debug for Inspector<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Inspector").finish_non_exhaustive()
    }
}
