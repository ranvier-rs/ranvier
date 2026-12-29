//! Writes down who wanted to change something, before it is done.

use crate::Inspector;
use crate::asking::{Sees, known};
use crate::seen::Became;
use bytes::Bytes;
use percent_encoding::percent_decode_str;
use ranvier::{Caller, Store};
use ranvier_http::http::Method;
use ranvier_http::{Contract, FromRequest, Next, Policy, Problem, Reply, Request, Response};
use serde_json::{Map, Value};
use std::error::Error;
use std::future::ready;
use std::pin::Pin;
use std::sync::Arc;
use uuid::Uuid;

type BoxError = Box<dyn Error + Send + Sync>;
type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, BoxError>> + Send + 'a>>;

/// What somebody wants the inspector to change. There are two of each: one before it is
/// done, and one that says what came of it.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Asked {
    /// The same for both, and for no others.
    pub request: String,
    /// Who asks.
    pub by: Caller,
    /// The `operationId` of the OpenAPI document, such as `act` or `cancel`.
    pub what: String,
    /// What it is about, such as `executions/refund-1`, `schedules/nightly` or `store`.
    pub target: String,
    /// The tenant of that execution, or of whoever asks. Nothing if it is about none.
    pub tenant: Option<String>,
    /// Why, in their words.
    pub reason: Option<String>,
    /// The revision, the mode, and the action without its value: that may be anything of the
    /// application.
    pub detail: Value,
    /// The status of the answer. Nothing before it is done. If there is no second one, nobody
    /// knows whether it was: the journal does.
    pub status: Option<u16>,
    /// Whether nothing has happened yet, because another person has to approve it.
    pub is_proposed: bool,
}

/// Which entries somebody looks for. All that is said has to be true of them.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Look {
    /// What they are about.
    pub target: Option<String>,
    /// Who did it.
    pub subject: Option<String>,
    /// Their tenant. Always there if whoever looks has one.
    pub tenant: Option<String>,
    /// What was done.
    pub what: Option<String>,
    /// The request they belong to.
    pub request: Option<String>,
    /// Those with a smaller number.
    pub before: Option<i64>,
    /// At most so many, from 1 to 500.
    pub limit: u32,
}

/// An entry of an [`Auditor`], whoever has written it.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Written {
    /// Its number. A later one has a larger one.
    pub id: i64,
    /// When it was written, in microseconds since 1970.
    pub at: i64,
    /// What was done.
    pub what: String,
    /// What it was done to.
    pub target: Option<String>,
    /// Who did it.
    pub subject: String,
    /// The credential that acted for them.
    pub via: Option<String>,
    /// Whether that is an automated tool.
    pub agent: bool,
    /// The tenant it is about.
    pub tenant: Option<String>,
    /// Why they did it.
    pub reason: Option<String>,
    /// What came of it.
    pub outcome: Option<String>,
    /// The request it belongs to.
    pub request: Option<String>,
    /// Anything else.
    pub detail: Value,
    /// Whether a change of it would be found.
    pub is_sealed: bool,
}

/// Whether the entries are as they were.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Proof {
    /// How many entries were looked at and are as they were.
    pub entries: i64,
    /// Up to this seal the entries are in files, and were not looked at.
    pub archived_to: Option<i64>,
    /// How many are not sealed yet.
    pub open: i64,
    /// When the oldest of those was written, in microseconds since 1970.
    pub open_since: Option<i64>,
    /// What is not as it was. Nothing if all is well.
    pub broken: Vec<String>,
}

/// Keeps what people want to change, such as the `Log` of `ranvier-audit`.
pub trait Auditor: Send + Sync + 'static {
    /// Writes it down. If this fails before something is done, it is not done.
    fn record(&self, asked: &Asked) -> impl Future<Output = Result<(), BoxError>> + Send;

    /// Finds entries, the last one first. Without this nobody can look at them here.
    fn find(
        &self,
        _: &Look,
    ) -> impl Future<Output = Result<Option<Vec<Written>>, BoxError>> + Send {
        ready(Ok(None))
    }

    /// Reads all entries. Without this nobody can ask for it here.
    fn check(&self) -> impl Future<Output = Result<Option<Proof>, BoxError>> + Send {
        ready(Ok(None))
    }
}

pub(crate) trait AnyAuditor: Send + Sync {
    fn record<'a>(&'a self, asked: &'a Asked) -> BoxFuture<'a, ()>;
    fn find<'a>(&'a self, look: &'a Look) -> BoxFuture<'a, Option<Vec<Written>>>;
    fn check(&self) -> BoxFuture<'_, Option<Proof>>;
}

impl<A: Auditor> AnyAuditor for A {
    fn record<'a>(&'a self, asked: &'a Asked) -> BoxFuture<'a, ()> {
        Box::pin(Auditor::record(self, asked))
    }

    fn find<'a>(&'a self, look: &'a Look) -> BoxFuture<'a, Option<Vec<Written>>> {
        Box::pin(Auditor::find(self, look))
    }

    fn check(&self) -> BoxFuture<'_, Option<Proof>> {
        Box::pin(Auditor::check(self))
    }
}

/// Around every route. Those that change nothing are let through.
pub(crate) struct Audited;

impl<S: Store> Policy<Inspector<S>> for Audited {
    fn describe(&self, _: &mut Contract) {}

    async fn around(
        &self,
        mut request: Request,
        inspector: &Arc<Inspector<S>>,
        next: Next,
    ) -> Response {
        let what = next.contract().and_then(|route| route.id.clone());
        let (Some(auditor), Some(what)) = (&inspector.auditor, what) else {
            return next.run(request).await;
        };
        if request.method() == Method::GET {
            return next.run(request).await;
        }
        let asks: Result<Sees<S>, _> = Sees::take(&mut request, inspector).await;
        // Nobody is named who has not come with a credential. One that says that it acts for
        // somebody and may not is named itself.
        let (by, sees) = match &asks {
            Ok(asks) => (asks.caller.clone(), Some(&asks.client)),
            Err(_) => match known(request.headers(), inspector) {
                Ok(credential) => (credential.caller.clone(), None),
                Err(answer) => return answer,
            },
        };
        let body = Bytes::take(&mut request, inspector).await;
        let said = body.as_deref().unwrap_or_default();
        let said: Value = serde_json::from_slice(said).unwrap_or_default();
        let template = next.contract().map_or("", |route| &route.path);
        let target = target(template, request.uri().path());
        let mut tenant = by.tenant.clone();
        if let (None, Some(sees), Some(id)) = (&tenant, sees, target.strip_prefix("executions/")) {
            tenant = sees.explain(id).await.ok().and_then(|it| it.summary.tenant);
        }
        let mut asked = Asked {
            request: Uuid::new_v4().simple().to_string(),
            by,
            what,
            target,
            tenant,
            reason: said["reason"].as_str().map(ToOwned::to_owned),
            detail: detail(&said),
            status: None,
            is_proposed: false,
        };
        if let Err(error) = auditor.record(&asked).await {
            tracing::error!(
                error,
                "nothing is changed, because it cannot be written down"
            );
            let why = "nothing is changed, because it cannot be written down who asked for it";
            return Problem::new(503, why).into_response();
        }
        let answer = match (asks, body) {
            (Ok(_), Ok(body)) => {
                *request.body_mut() = body.into();
                next.run(request).await
            }
            (Err(answer), _) | (_, Err(answer)) => answer,
        };
        asked.status = Some(answer.status().as_u16());
        asked.is_proposed = answer.extensions().get() == Some(&Became::Proposed);
        if let Err(error) = auditor.record(&asked).await {
            let (request, status) = (&asked.request, asked.status);
            tracing::error!(
                error,
                request,
                status,
                "what came of it cannot be written down"
            );
        }
        answer
    }
}

/// What is known not to be a value of the application, wherever somebody has put one.
fn detail(said: &Value) -> Value {
    let only = |said: &Value, names: &[&str]| {
        let all = names
            .iter()
            .map(|name| ((*name).to_owned(), said[*name].clone()));
        let all: Map<_, _> = all.filter(|(_, it)| !it.is_null()).collect();
        (!all.is_empty()).then_some(all)
    };
    let mut detail = only(said, &["revision", "mode"]).unwrap_or_default();
    let action = only(&said["action"], &["kind", "step", "new_id"]);
    detail.extend(action.map(|action| ("action".to_owned(), action.into())));
    if detail.is_empty() {
        Value::Null
    } else {
        detail.into()
    }
}

/// The part of a path after the version up to the first name in it.
fn target(template: &str, path: &str) -> String {
    let parts = template.split('/').zip(path.split('/')).skip(2);
    let mut target = String::new();
    for (index, (part, is)) in parts.enumerate() {
        if part.starts_with('{') {
            let name = percent_decode_str(is).decode_utf8_lossy();
            return format!("{target}/{name}");
        }
        if index == 0 {
            is.clone_into(&mut target);
        }
    }
    target
}

#[cfg(test)]
mod tests {
    use super::target;

    #[test]
    fn ins_017_what_a_request_is_about() {
        for (template, path, expected) in [
            (
                "/v1/executions/{id}/actions",
                "/v1/executions/a%2Fb/actions",
                "executions/a/b",
            ),
            (
                "/v1/schedules/{name}",
                "/v1/schedules/nightly",
                "schedules/nightly",
            ),
            ("/v1/store/mode", "/v1/store/mode", "store"),
        ] {
            assert_eq!(target(template, path), expected);
        }
    }
}
