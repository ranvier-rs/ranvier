//! Who asks, from the headers of a request.

use crate::Inspector;
use crate::credentials::Credential;
use percent_encoding::percent_decode;
use ranvier::{Caller, Client, Store};
use ranvier_http::http::{HeaderMap, HeaderValue, header};
use ranvier_http::{Contract, FromRequest, Problem, Reply, Request, Response, SecurityScheme};
use std::sync::Arc;

/// The person a credential acts for. This and the next one are percent-encoded UTF-8.
pub(crate) const FOR: &str = "ranvier-for";
/// The tenant of that person, or `*` if they see all of them.
pub(crate) const FOR_TENANT: &str = "ranvier-for-tenant";
/// The roles of that person, with a comma between them.
pub(crate) const FOR_ROLES: &str = "ranvier-for-roles";

/// Who may decide.
const OPERATOR: &str = "operator";

/// The executions as whoever asks may see them.
pub(crate) struct Sees<S> {
    pub(crate) client: Client<S>,
    pub(crate) caller: Caller,
    may_approve: bool,
}

impl<S: Store> Sees<S> {
    /// Whether they can agree with what somebody else has proposed.
    pub(crate) fn may_approve(&self) -> bool {
        self.may_approve && self.is_operator() && !self.caller.agent
    }

    pub(crate) fn is_operator(&self) -> bool {
        self.caller.roles.iter().any(|role| role == OPERATOR)
    }
}

impl<S: Store> FromRequest<Inspector<S>> for Sees<S> {
    fn describe(contract: &mut Contract) {
        contract.needs([SecurityScheme::bearer()]);
        contract.refuses(400, "a header about the person it acts for is not right");
        contract.refuses(403, "whoever asks may not do this");
    }

    fn keep(&self) -> Option<Self> {
        Some(Self {
            client: self.client.clone(),
            caller: self.caller.clone(),
            may_approve: self.may_approve,
        })
    }

    async fn from_request(
        request: &mut Request,
        inspector: &Arc<Inspector<S>>,
    ) -> Result<Self, Response> {
        let (caller, may_approve) = who(request.headers(), inspector)?;
        // Whoever has no tenant has said so.
        let client = inspector.client.by(caller.clone()).across_tenants();
        Ok(Self {
            client,
            caller,
            may_approve,
        })
    }
}

/// Whoever may say what should become of an execution. What an automated tool says is only
/// proposed.
pub(crate) struct Proposes<S>(pub(crate) Client<S>);

impl<S: Store> FromRequest<Inspector<S>> for Proposes<S> {
    fn describe(contract: &mut Contract) {
        Sees::<S>::describe(contract);
    }

    async fn from_request(
        request: &mut Request,
        inspector: &Arc<Inspector<S>>,
    ) -> Result<Self, Response> {
        let asks = Sees::take(request, inspector).await?;
        if !asks.is_operator() {
            let why = "only for those with the role `operator`";
            return Err(Problem::new(403, why).into_response());
        }
        Ok(Self(asks.client))
    }
}

/// Whoever may change something at once.
pub(crate) struct Decides<S>(pub(crate) Client<S>);

impl<S: Store> FromRequest<Inspector<S>> for Decides<S> {
    fn describe(contract: &mut Contract) {
        Sees::<S>::describe(contract);
    }

    async fn from_request(
        request: &mut Request,
        inspector: &Arc<Inspector<S>>,
    ) -> Result<Self, Response> {
        let Proposes(client) = Proposes::take(request, inspector).await?;
        if Sees::take(request, inspector).await?.caller.agent {
            let why = "an automated tool can only propose an action";
            return Err(Problem::new(403, why).into_response());
        }
        Ok(Self(client))
    }
}

/// An answer that says how to come with a credential.
struct Unknown(&'static str);

impl From<Unknown> for Response {
    fn from(Unknown(why): Unknown) -> Self {
        let mut response = Problem::new(401, why).into_response();
        let how = HeaderValue::from_static("Bearer");
        response.headers_mut().insert(header::WWW_AUTHENTICATE, how);
        response
    }
}

/// Whose token it is.
pub(crate) fn known<'a, S>(
    headers: &HeaderMap,
    inspector: &'a Inspector<S>,
) -> Result<&'a Credential, Response> {
    let said = headers.get(header::AUTHORIZATION);
    let said = said.ok_or(Unknown("send a token: `authorization: Bearer …`"))?;
    let token = said.to_str().ok().and_then(|said| said.split_once(' '));
    let token = token.filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"));
    let known = token.and_then(|(_, token)| inspector.credentials.of(token.trim()));
    known.ok_or_else(|| {
        tracing::warn!("somebody came with a token that nobody has");
        Unknown("nobody has this token").into()
    })
}

/// The caller, and whether their credential lets them approve.
fn who<S>(headers: &HeaderMap, inspector: &Inspector<S>) -> Result<(Caller, bool), Response> {
    let credential = known(headers, inspector)?;
    let refused = |status, why: &str| Problem::new(status, why).into_response();
    let person = text(headers, FOR)?;
    let tenant = text(headers, FOR_TENANT)?;
    let roles = text(headers, FOR_ROLES)?;
    let Some(person) = person else {
        return match tenant.or(roles) {
            Some(_) => Err(refused(400, "it does not say who the person is")),
            None => Ok((credential.caller.clone(), true)),
        };
    };
    let Some(scope) = &credential.acts else {
        return Err(refused(403, "this credential does not act for others"));
    };
    // If it is forgotten, that does not mean all of them.
    let is_all = headers.get(FOR_TENANT).is_some_and(|said| said == "*");
    let tenant = match tenant {
        _ if is_all => None,
        Some(tenant) => Some(tenant),
        None => return Err(refused(400, "it does not say which tenant, or `*`")),
    };
    if is_all && credential.caller.tenant.is_some() {
        return Err(refused(403, "the credential does not reach this tenant"));
    }
    let roles = roles.unwrap_or_default();
    let roles: Vec<_> = roles
        .split(',')
        .map(|role| role.trim().to_owned())
        .collect();
    let caller = &credential.caller;
    let person = caller.acting_for(scope, person, tenant.as_deref(), &roles);
    let person = person.map_err(|error| refused(403, &error.to_string()))?;
    Ok((person, scope.may_approve()))
}

/// What a header says. Names can have any letters, and headers cannot.
fn text(headers: &HeaderMap, name: &str) -> Result<Option<String>, Response> {
    let mut all = headers.get_all(name).iter();
    let Some(said) = all.next() else {
        return Ok(None);
    };
    let text = percent_decode(said.as_bytes()).decode_utf8();
    match text {
        Ok(text) if all.next().is_none() => Ok(Some(text.into_owned())),
        _ => {
            let why = format!("`{name}` is there twice, or is not percent-encoded UTF-8");
            Err(Problem::new(400, why).into_response())
        }
    }
}
