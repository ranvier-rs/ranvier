//! The Inspectors of the services, asked in the name of whoever is logged in.

use crate::Studio;
use crate::login::{Person, Who};
use crate::settings::Service;
use ranvier_http::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use ranvier_http::{Body, Json, Page, Path, Problem, Reply, Response, State};
use reqwest::{Client, RequestBuilder, Url, redirect};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::error::Error;
use std::time::Duration;
use tokio::task::JoinSet;

/// The version of the operations API that the pages know.
const API: &str = "v1";

/// To find out who is there.
const GREETING: Duration = Duration::from_secs(5);
/// Longer than an Inspector takes: 5 minutes for what reads everything.
const LONGEST: Duration = Duration::from_secs(310);

/// What the value of a step can have, and more.
const LARGEST: usize = 2 << 20;
/// What an Inspector says about itself.
const LARGEST_GREETING: usize = 64 << 10;

pub(crate) struct Services(Vec<Known>);

struct Known {
    name: String,
    url: Url,
    http: Client,
}

/// A service, and whether its Inspector can be used.
#[derive(Serialize, JsonSchema)]
#[schemars(rename = "Service")]
pub(crate) struct Seen {
    name: String,
    /// Where its Inspector is, for the command line.
    url: String,
    /// Who the Inspector takes you for. Nothing: it cannot be used.
    you: Option<You>,
    /// Why it cannot be used.
    trouble: Option<String>,
}

/// What an Inspector lets somebody do.
#[derive(Serialize, Deserialize, JsonSchema)]
pub(crate) struct You {
    subject: String,
    /// The credential of Studio.
    via: Option<String>,
    /// The only tenant they see. Nothing: all of them.
    tenant: Option<String>,
    /// Those of their roles that Studio can hand on.
    roles: Vec<String>,
    /// Whether they can approve here. If not, they do it with a credential of their own.
    may_approve: bool,
}

#[derive(Deserialize)]
struct About {
    name: String,
    version: String,
    apis: Vec<String>,
    you: You,
}

impl Services {
    /// Reads their tokens.
    pub(crate) fn new(services: Vec<Service>) -> Result<Self, String> {
        let known = services.into_iter().map(|service| {
            let of = |error: String| format!("the service {:?}: {error}", service.name);
            let token = service.token().map_err(of)?;
            let mut http = Client::builder()
                .default_headers(HeaderMap::from_iter([(header::AUTHORIZATION, token)]))
                .user_agent(concat!("ranvier-studio/", env!("CARGO_PKG_VERSION")))
                // The token is for this server and no other one.
                .redirect(redirect::Policy::none())
                .connect_timeout(GREETING);
            if service.url.scheme() == "http" {
                // A proxy would read the token.
                http = http.no_proxy();
            }
            let http = http.build().map_err(|error| of(error.to_string()))?;
            Ok(Known {
                name: service.name,
                url: service.url,
                http,
            })
        });
        known.collect::<Result<_, String>>().map(Self)
    }
}

impl Known {
    fn ask(&self, method: Method, url: Url, who: &Who) -> RequestBuilder {
        let asked = self.http.request(method, url);
        let headers = who.headers().into_iter();
        headers.fold(asked, |asked, (name, value)| asked.header(name, value))
    }

    async fn greet(&self, who: &Who) -> Result<You, String> {
        let asked = self.ask(Method::GET, self.url.clone(), who);
        let asked = asked.timeout(GREETING).send().await;
        let answer = asked.map_err(|error| last(&error))?;
        match answer.status() {
            StatusCode::OK => {}
            StatusCode::UNAUTHORIZED => return Err(STRANGER.to_owned()),
            StatusCode::FORBIDDEN => {
                return Err("its credential for Studio does not reach you".to_owned());
            }
            status => return Err(format!("there is no Inspector: it answers with {status}")),
        }
        let body = whole(answer, LARGEST_GREETING).await?;
        let about = serde_json::from_slice::<About>(&body).ok();
        let about = about.filter(|about| about.name == "ranvier-inspector");
        let about = about.ok_or("there is something else than an Inspector of this time")?;
        if !about.apis.iter().any(|api| api == API) {
            return Err(format!(
                "Studio knows the version {API} of the API, and this Inspector has {}: take \
                 the Studio that belongs to its version, {}",
                about.apis.join(", "),
                about.version
            ));
        }
        Ok(about.you)
    }
}

const STRANGER: &str = "it does not know the token of Studio";

/// What it has answered, and no more than there can be.
pub(crate) async fn whole(mut answer: reqwest::Response, most: usize) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    while let Some(part) = answer.chunk().await.map_err(|error| last(&error))? {
        body.extend_from_slice(&part);
        if body.len() > most {
            return Err("its answer is too long".to_owned());
        }
    }
    Ok(body)
}

/// What it was in the end, without the address.
pub(crate) fn last(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        return "it does not answer in time".to_owned();
    }
    let mut last: &dyn Error = error;
    while let Some(source) = last.source() {
        last = source;
    }
    format!("it cannot be reached: {last}")
}

pub(crate) async fn list(Person(who): Person, State(studio): State<Studio>) -> Json<Page<Seen>> {
    let mut greetings = JoinSet::new();
    for at in 0..studio.services.0.len() {
        let (studio, who) = (studio.clone(), who.clone());
        greetings.spawn(async move {
            let service = &studio.services.0[at];
            let greeting = service.greet(&who).await;
            let (you, trouble) = match greeting {
                Ok(you) => (Some(you), None),
                Err(trouble) => (None, Some(trouble)),
            };
            let seen = Seen {
                name: service.name.clone(),
                url: service.url.to_string(),
                you,
                trouble,
            };
            (at, seen)
        });
    }
    let mut all = greetings.join_all().await;
    all.sort_by_key(|(at, _)| *at);
    Json(Page {
        items: all.into_iter().map(|(_, seen)| seen).collect(),
        next: None,
    })
}

/// Hands on what the operations API of a service is asked, and its answer as it is.
pub(crate) async fn hand_on(
    Person(who): Person,
    State(studio): State<Studio>,
    Path((name, _)): Path<(String, String)>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    mut body: Body,
) -> Result<Response, Response> {
    let refuse = |status, why: &str| Problem::new(status, why).into_response();
    let known = studio.services.0.iter().find(|it| it.name == name);
    let known = known.ok_or_else(|| refuse(404, "there is no such service"))?;
    let url = below(&known.url, &uri).ok_or_else(|| refuse(404, "there is no such path"))?;

    let body = body.read(LARGEST).await.map_err(Reply::into_response)?;
    let mut asked = known.ask(method.clone(), url, &who).timeout(LONGEST);
    if let Some(kind) = headers.get(header::CONTENT_TYPE) {
        asked = asked.header(header::CONTENT_TYPE, kind);
    }
    let answer = asked.body(body).send().await.map_err(|error| {
        let trouble = last(&error);
        tracing::warn!(service = name, trouble, "an Inspector does not answer");
        let mut why = format!("{name}: {trouble}");
        if method != Method::GET {
            why += ". It may have been done all the same: look before you do it again";
        }
        refuse(502, &why)
    })?;
    let status = answer.status();
    // For the page these would mean that somebody has to log in again, or is sent elsewhere.
    if status == StatusCode::UNAUTHORIZED || status.is_redirection() {
        let why = match status {
            StatusCode::UNAUTHORIZED => STRANGER,
            _ => "there is no Inspector: it sends somewhere else",
        };
        return Err(refuse(502, &format!("{name}: {why}")));
    }
    if method != Method::GET {
        let path = uri.path();
        tracing::info!(name = who.name, %method, path, %status, "handed on");
    }
    let kept = [header::CONTENT_TYPE, header::RETRY_AFTER];
    let kept: Vec<(_, HeaderValue)> = kept
        .into_iter()
        .filter_map(|name| Some((name.clone(), answer.headers().get(&name)?.clone())))
        .collect();
    let mut response = Response::new(Body::new(reqwest::Body::from(answer)));
    *response.status_mut() = status;
    response.headers_mut().extend(kept);
    Ok(response)
}

/// The same path below another address, if it does not lead out of the version of the API
/// again: `..` would, also if it is encoded.
fn below(base: &Url, uri: &Uri) -> Option<Url> {
    // `/api/services/{service}/v1/…`
    let path = uri.path().splitn(5, '/').last()?;
    let mut url = base.clone();
    let root = format!("{}/", base.path().trim_end_matches('/'));
    url.set_path(&format!("{root}{path}"));
    url.set_query(uri.query());
    let api = format!("{root}{API}/");
    url.path().starts_with(&api).then_some(url)
}
