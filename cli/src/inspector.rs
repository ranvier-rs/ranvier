//! The operations API of a service, as somebody who uses it.

use crate::seen::{About, Text};
use clap::Args;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use reqwest::{Client, Method, Response, StatusCode, Url, redirect};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::error::Error;
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::Duration;

const TOKEN: &str = "RANVIER_INSPECTOR_TOKEN";

/// The version of the API that this program knows.
const API: &str = "v1";

/// Longer than the server takes: 30 seconds, or 5 minutes for what reads everything.
const TIMEOUT: Duration = Duration::from_secs(40);
const LONG_TIMEOUT: Duration = Duration::from_secs(310);

/// The largest answer that is read.
const LIMIT: usize = 64 << 20;

/// Whom to ask, and as whom.
#[derive(Args, Debug)]
pub(crate) struct Access {
    /// The address of the Inspector, such as `https://ops.example.com`
    #[arg(
        long,
        env = "RANVIER_INSPECTOR_URL",
        hide_env_values = true,
        global = true,
        value_name = "URL"
    )]
    url: Option<String>,
    /// The file with your token. Without it, the token is in RANVIER_INSPECTOR_TOKEN
    #[arg(long, global = true, value_name = "FILE")]
    token_file: Option<PathBuf>,
    /// Sends the token over http:// to another computer. Whoever is in between can take it
    #[arg(long, global = true)]
    unencrypted: bool,
}

/// Why there is no answer, or a no.
#[derive(Debug, PartialEq)]
pub(crate) enum Trouble {
    /// It cannot be asked like this.
    Usage(String),
    /// Nobody answers whom this program understands.
    Unreachable(String),
    /// The server does not do it.
    Refused(Refusal),
}

#[derive(Debug, PartialEq)]
pub(crate) struct Refusal {
    status: StatusCode,
    /// As the server gave it.
    body: Value,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Problem {
    title: Option<Text>,
    detail: Option<Text>,
    errors: Vec<Wrong>,
    revision: Option<u64>,
}

/// Something that is wrong with a request.
#[derive(Deserialize)]
struct Wrong {
    #[serde(alias = "parameter")]
    pointer: Option<Text>,
    detail: Text,
}

impl Trouble {
    /// What the program ends with.
    pub(crate) fn code(&self) -> u8 {
        match self {
            Self::Refused(refusal) if refusal.status.is_client_error() => 1,
            Self::Usage(_) => 2,
            Self::Refused(_) | Self::Unreachable(_) => 3,
        }
    }

    pub(crate) fn text(&self, as_json: bool) -> String {
        match self {
            Self::Refused(refusal) if as_json => refusal.body.to_string(),
            Self::Refused(refusal) => refusal.text(),
            Self::Usage(why) | Self::Unreachable(why) if as_json => {
                serde_json::json!({ "title": why }).to_string()
            }
            Self::Usage(why) | Self::Unreachable(why) => why.clone(),
        }
    }
}

impl Refusal {
    fn text(&self) -> String {
        let problem = Problem::deserialize(&self.body).unwrap_or_default();
        let what = problem.detail.or(problem.title);
        let what = what.map_or_else(|| self.status.to_string(), |what| what.to_string());
        let mut text = match self.status {
            StatusCode::UNAUTHORIZED => format!("the server does not know this token: {what}"),
            _ => what,
        };
        for wrong in problem.errors {
            let at = wrong.pointer.map_or(String::new(), |at| format!("{at}: "));
            text += &format!("\n  {at}{}", wrong.detail);
        }
        if let Some(revision) = problem.revision {
            text +=
                &format!("\nIts revision is now {revision}. Look at it again before you decide");
        }
        text
    }
}

/// One thing to ask for.
#[derive(Debug)]
pub(crate) struct Ask {
    pub(crate) method: Method,
    /// Below the version of the API. They are encoded here.
    pub(crate) path: Vec<String>,
    pub(crate) query: Vec<(&'static str, String)>,
    pub(crate) body: Option<Value>,
    /// It reads everything there is.
    pub(crate) is_slow: bool,
}

impl Ask {
    pub(crate) fn new(method: Method, path: &[&str]) -> Self {
        Self {
            method,
            path: path.iter().map(|part| (*part).to_owned()).collect(),
            query: Vec::new(),
            body: None,
            is_slow: false,
        }
    }

    pub(crate) fn get(path: &[&str]) -> Self {
        Self::new(Method::GET, path)
    }

    pub(crate) fn with(mut self, name: &'static str, value: Option<impl ToString>) -> Self {
        self.query
            .extend(value.map(|value| (name, value.to_string())));
        self
    }

    pub(crate) fn body(self, body: Value) -> Self {
        let body = Some(body);
        Self { body, ..self }
    }

    pub(crate) fn slow(self) -> Self {
        let is_slow = true;
        Self { is_slow, ..self }
    }
}

#[derive(Debug)]
pub(crate) struct Inspector {
    http: Client,
    address: Url,
    pub(crate) about: About,
    /// The same, as the server gave it.
    pub(crate) greeting: String,
}

impl Inspector {
    /// Asks who is there before anything else, so that a server of another time is not told
    /// to do something it may understand differently.
    pub(crate) async fn connect(access: &Access) -> Result<Self, Trouble> {
        let address = access.address()?;
        let mut token = HeaderValue::from_str(&format!("Bearer {}", access.token()?))
            .map_err(|_| Trouble::Usage("the token has characters that no token has".to_owned()))?;
        token.set_sensitive(true);
        let mut http = Client::builder()
            .default_headers(HeaderMap::from_iter([(AUTHORIZATION, token)]))
            .user_agent(concat!("ranvier-cli/", env!("CARGO_PKG_VERSION")))
            // The token is for this server and no other one.
            .redirect(redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10));
        if address.scheme() == "http" {
            // A proxy would read the token.
            http = http.no_proxy();
        }
        let http = http
            .build()
            .map_err(|error| unreachable(&address, &error))?;
        let about = http.get(address.clone()).timeout(TIMEOUT).send().await;
        let about = about.map_err(|error| unreachable(&address, &error))?;
        let nobody =
            |why: &str| Trouble::Unreachable(format!("there is no Inspector at {address}: {why}"));
        if about.status().is_redirection() {
            let to = about
                .headers()
                .get("location")
                .and_then(|to| to.to_str().ok());
            let to = Text::from(to.unwrap_or("somewhere else").to_owned());
            return Err(nobody(&format!("it sends to {to}, which is not followed")));
        }
        let about = match read(about, &address).await {
            Err(Trouble::Refused(refusal)) if refusal.status == StatusCode::NOT_FOUND => {
                return Err(nobody("there is something else"));
            }
            about => about?,
        };
        let greeting = String::from_utf8_lossy(&about).into_owned();
        let about: About =
            serde_json::from_slice(&about).map_err(|_| nobody("there is something else"))?;
        if about.name.as_str() != "ranvier-inspector" {
            return Err(nobody("there is something else"));
        }
        if !about.apis.iter().any(|api| api.as_str() == API) {
            let apis: Vec<_> = about.apis.iter().map(Text::as_str).collect();
            return Err(Trouble::Unreachable(format!(
                "this program knows the version {API} of the API, and the server at {address} has {}. \
                 Take the `ranvier-cli` that belongs to the server, which has version {}",
                apis.join(", "),
                about.version
            )));
        }
        Ok(Self {
            http,
            address,
            about,
            greeting,
        })
    }

    /// The answer as the server gave it. It is empty if there is nothing to say.
    pub(crate) async fn ask(&self, ask: &Ask) -> Result<Vec<u8>, Trouble> {
        let mut url = self.address.clone();
        // These would be the way up, also if they are encoded.
        if let Some(part) = ask
            .path
            .iter()
            .find(|part| [".", ".."].contains(&part.as_str()))
        {
            return Err(Trouble::Usage(format!(
                "{part:?} cannot be asked for over HTTP"
            )));
        }
        if let Ok(mut path) = url.path_segments_mut() {
            path.pop_if_empty().push(API).extend(&ask.path);
        }
        let limit = if ask.is_slow { LONG_TIMEOUT } else { TIMEOUT };
        let mut request = self.http.request(ask.method.clone(), url).timeout(limit);
        if !ask.query.is_empty() {
            request = request.query(&ask.query);
        }
        if let Some(body) = &ask.body {
            request = request.json(body);
        }
        let answer = async {
            read(
                request
                    .send()
                    .await
                    .map_err(|error| unreachable(&self.address, &error))?,
                &self.address,
            )
            .await
        };
        answer.await.map_err(|trouble| match trouble {
            Trouble::Unreachable(why) if ask.method != Method::GET => Trouble::Unreachable(
                format!("{why}\nIt may have been done all the same: look before you do it again"),
            ),
            trouble => trouble,
        })
    }

    pub(crate) async fn get<T: DeserializeOwned>(&self, ask: &Ask) -> Result<T, Trouble> {
        understand(&self.ask(ask).await?)
    }
}

pub(crate) fn understand<T: DeserializeOwned>(answer: &[u8]) -> Result<T, Trouble> {
    serde_json::from_slice(answer).map_err(|error| {
        Trouble::Unreachable(format!(
            "the answer of the server cannot be understood: {error}"
        ))
    })
}

fn unreachable(address: &Url, error: &reqwest::Error) -> Trouble {
    let mut last: &dyn Error = error;
    while let Some(source) = last.source() {
        last = source;
    }
    let what = if error.is_timeout() {
        "does not answer in time".to_owned()
    } else {
        format!("cannot be reached: {last}")
    };
    Trouble::Unreachable(format!("{address} {what}"))
}

async fn read(mut answer: Response, address: &Url) -> Result<Vec<u8>, Trouble> {
    let status = answer.status();
    let mut body = Vec::new();
    while let Some(part) = answer
        .chunk()
        .await
        .map_err(|error| unreachable(address, &error))?
    {
        body.extend_from_slice(&part);
        if body.len() > LIMIT {
            return Err(Trouble::Unreachable(format!(
                "the answer of {address} does not end"
            )));
        }
    }
    if status.is_success() {
        return Ok(body);
    }
    match serde_json::from_slice(&body) {
        Ok(body @ Value::Object(_)) => Err(Trouble::Refused(Refusal { status, body })),
        // It is not from the Inspector, but from something before it.
        _ => Err(Trouble::Unreachable(format!(
            "{address} answers with {status}"
        ))),
    }
}

impl Access {
    fn address(&self) -> Result<Url, Trouble> {
        let usage = |why: &str| Trouble::Usage(why.to_owned());
        let text = self.url.as_deref().ok_or_else(|| {
            usage("where is the Inspector? Say it with --url or in RANVIER_INSPECTOR_URL")
        })?;
        let url: Url = text.parse().map_err(|_| usage("the address is no URL"))?;
        let is_http = ["http", "https"].contains(&url.scheme());
        let is_plain = url.query().is_none() && url.fragment().is_none();
        // It is not repeated: it could be a password.
        if !is_http || !is_plain || !url.username().is_empty() || url.password().is_some() {
            return Err(usage(
                "the address must be http:// or https://, a host and maybe a path, without a password",
            ));
        }
        let host = url.host_str().unwrap_or_default();
        let ip = host.trim_matches(['[', ']']).parse::<IpAddr>();
        let is_here = host == "localhost" || ip.is_ok_and(|ip| ip.is_loopback());
        if url.scheme() == "http" && !is_here && !self.unencrypted {
            return Err(usage(
                "whoever is between here and that server could take the token: use https://, \
                 or say --unencrypted if nobody is",
            ));
        }
        Ok(url)
    }

    fn token(&self) -> Result<String, Trouble> {
        let token = match &self.token_file {
            Some(file) => std::fs::read_to_string(file)
                .map_err(|error| Trouble::Usage(format!("{}: {error}", file.display())))?,
            None => std::env::var(TOKEN).unwrap_or_default(),
        };
        let token = token.trim();
        if token.is_empty() {
            let why = format!("who are you? Give your token in {TOKEN} or with --token-file");
            return Err(Trouble::Usage(why));
        }
        Ok(token.to_owned())
    }
}
