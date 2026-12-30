//! What the file says that Studio is started with.

use argon2::password_hash::phc::PasswordHash;
use reqwest::Url;
use reqwest::header::HeaderValue;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use std::collections::BTreeSet;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Settings {
    /// Only this computer, if it does not say more.
    #[serde(default = "here")]
    pub(crate) listen: SocketAddr,
    pub(crate) tls: Option<Files>,
    /// Neither this server nor a proxy in front of it has HTTPS. Whoever is in between
    /// reads the passwords.
    #[serde(default)]
    pub(crate) without_https: bool,
    /// Their networks. They say where a request comes from.
    #[serde(default)]
    pub(crate) trust_proxies: Vec<String>,
    pub(crate) services: Vec<Service>,
    #[serde(default)]
    pub(crate) operators: Vec<Operator>,
    pub(crate) provider: Option<Provider>,
}

fn address<'de, D: Deserializer<'de>>(from: D) -> Result<Url, D::Error> {
    let text = String::deserialize(from)?;
    // It is not repeated: it could have a password in it.
    text.parse().map_err(|_| D::Error::custom("this is no URL"))
}

fn here() -> SocketAddr {
    (Ipv4Addr::LOCALHOST, 8080).into()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Files {
    pub(crate) certificate: PathBuf,
    pub(crate) key: PathBuf,
}

/// An application whose Inspector it asks.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Service {
    pub(crate) name: String,
    #[serde(deserialize_with = "address")]
    pub(crate) url: Url,
    /// With the token of a credential that acts for others.
    pub(crate) token_file: PathBuf,
    /// The token goes over `http://` to another computer.
    #[serde(default)]
    pub(crate) unencrypted: bool,
}

/// Where the people of an organisation log in to everything: an OpenID provider.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Provider {
    /// What people call it.
    pub(crate) title: String,
    /// Exactly as it is written in its tokens.
    pub(crate) issuer: String,
    /// What it says goes over `http://` from another computer.
    #[serde(default)]
    pub(crate) unencrypted: bool,
    /// What it calls Studio.
    pub(crate) client_id: String,
    /// Without one it takes Studio for a public client.
    pub(crate) client_secret_file: Option<PathBuf>,
    /// Where a browser finds Studio, and is sent back to.
    #[serde(deserialize_with = "address")]
    pub(crate) studio_url: Url,
    /// What is asked for besides `openid`, `profile` and `email`.
    #[serde(default)]
    pub(crate) scopes: Vec<String>,
    /// Which claim has the name that the journals get.
    pub(crate) name_claim: String,
    /// Nobody can have the email address of somebody else there, though it does not say whether
    /// it has verified them.
    #[serde(default)]
    pub(crate) trust_email: bool,
    /// The first that fits somebody says what they may do. If none does, they do not get in.
    pub(crate) people: Vec<People>,
}

/// Those of whom the provider says this.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct People {
    pub(crate) claim: String,
    /// The claim is this, or a list with this in it.
    pub(crate) value: String,
    #[serde(default)]
    pub(crate) roles: Vec<String>,
    pub(crate) tenant: Option<String>,
    #[serde(default)]
    pub(crate) all_tenants: bool,
}

/// Somebody who can log in with a password.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Operator {
    pub(crate) name: String,
    /// What `ranvier-studio hash` has made of it.
    pub(crate) password: String,
    #[serde(default)]
    pub(crate) roles: Vec<String>,
    pub(crate) tenant: Option<String>,
    #[serde(default)]
    pub(crate) all_tenants: bool,
}

/// The hash is not in it.
impl fmt::Debug for Operator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Operator")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// What a file has that nobody else may read.
fn secret(file: &Path) -> Result<String, String> {
    let of = |error: &dyn fmt::Display| format!("{}: {error}", file.display());
    let text = std::fs::read_to_string(file).map_err(|error| of(&error))?;
    match text.trim() {
        "" => Err(of(&"there is nothing in it")),
        text => Ok(text.to_owned()),
    }
}

/// `https://`, a host and maybe a path.
fn is_plain(url: &Url) -> bool {
    ["http", "https"].contains(&url.scheme())
        && url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

/// Nobody can be on the way to it.
pub(crate) fn is_private(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    let ip = host.trim_matches(['[', ']']).parse::<IpAddr>();
    let is_here = host == "localhost" || ip.is_ok_and(|ip| ip.is_loopback());
    url.scheme() == "https" || url.scheme() == "http" && is_here
}

impl Service {
    /// The header that every request to it has.
    pub(crate) fn token(&self) -> Result<HeaderValue, String> {
        let token = secret(&self.token_file)?;
        let token = HeaderValue::from_str(&format!("Bearer {token}"));
        let file = self.token_file.display();
        let mut token = token.map_err(|_| format!("{file}: this is no token"))?;
        token.set_sensitive(true);
        Ok(token)
    }

    fn fault(&self) -> Option<&'static str> {
        let Self { name, url, .. } = self;
        let is_strange = |c: char| !c.is_ascii_alphanumeric() && !"-_.".contains(c);
        match () {
            // It is in the address of its pages.
            () if name.is_empty() || name.contains(is_strange) || name.starts_with('.') => {
                Some("a name has letters, digits, `-`, `_` and `.` only")
            }
            () if !is_plain(url) => {
                Some("its `url` is `https://`, a host and maybe a path, without a password")
            }
            () if !is_private(url) && !self.unencrypted => Some(
                "whoever is on the way to it could take the token: use `https://`, or say \
                 `\"unencrypted\": true` if nobody is",
            ),
            () => None,
        }
    }
}

impl Settings {
    /// Paths in it are relative to the folder it is in.
    pub(crate) fn read(file: &Path) -> Result<Self, String> {
        let of = |error: &dyn fmt::Display| format!("{}: {error}", file.display());
        let text = std::fs::read_to_string(file).map_err(|error| of(&error))?;
        let mut settings: Self = serde_json::from_str(&text).map_err(|error| of(&error))?;
        settings.check().map_err(|error| of(&error))?;
        let folder = file.parent().unwrap_or(Path::new(""));
        for service in &mut settings.services {
            service.token_file = folder.join(&service.token_file);
        }
        if let Some(Files { certificate, key }) = &mut settings.tls {
            *certificate = folder.join(&certificate);
            *key = folder.join(&key);
        }
        let provider = settings.provider.as_mut();
        if let Some(file) = provider.and_then(|it| it.client_secret_file.as_mut()) {
            *file = folder.join(&file);
        }
        Ok(settings)
    }

    fn check(&self) -> Result<(), String> {
        if self.services.is_empty() || self.operators.is_empty() && self.provider.is_none() {
            return Err("it needs a service, and an operator or a provider".to_owned());
        }
        if self.tls.is_some() && self.without_https {
            return Err("it has `tls`, and says that it is without HTTPS".to_owned());
        }
        let mut names = BTreeSet::new();
        for service in &self.services {
            let of = |fault: &str| format!("the service {:?}: {fault}", service.name);
            if let Some(fault) = service.fault() {
                return Err(of(fault));
            }
            if !names.insert(&service.name) {
                return Err(of("it is there twice"));
            }
        }
        let mut names = BTreeSet::new();
        for operator in &self.operators {
            let of = |fault: &str| format!("the operator {:?}: {fault}", operator.name);
            if let Some(fault) = operator.fault() {
                return Err(of(fault));
            }
            if !names.insert(&operator.name) {
                return Err(of("this name is there twice"));
            }
        }
        if let Some(provider) = &self.provider {
            let fault = provider.fault(self.without_https);
            fault.map_or(Ok(()), |fault| Err(format!("the provider: {fault}")))?;
        }
        Ok(())
    }
}

/// What somebody may do is not said in a way that a service understands.
fn unclear(roles: &[String], tenant: Option<&str>, all_tenants: bool) -> Option<&'static str> {
    match () {
        () if tenant.is_some() == all_tenants => {
            Some("it needs either a `tenant` or `\"all_tenants\": true`")
        }
        () if roles.iter().any(|role| role.contains(',')) => Some("a role has no comma"),
        () => None,
    }
}

impl Provider {
    pub(crate) fn secret(&self) -> Result<Option<String>, String> {
        self.client_secret_file.as_deref().map(secret).transpose()
    }

    fn fault(&self, without_https: bool) -> Option<&'static str> {
        let issuer = self.issuer.parse::<Url>().ok().filter(is_plain);
        let studio = &self.studio_url;
        let said = [&self.title, &self.client_id, &self.name_claim];
        let mut said = said.into_iter().chain(&self.scopes);
        match () {
            () if said.any(String::is_empty) => Some("a text in it is empty"),
            () if issuer.is_none() => {
                Some("its `issuer` is `https://`, a host and maybe a path, without a password")
            }
            () if !issuer.is_some_and(|url| is_private(&url)) && !self.unencrypted => Some(
                "whoever is on the way to its `issuer` could log in as anybody: use `https://`, \
                 or say `\"unencrypted\": true` if nobody is",
            ),
            () if !is_plain(studio) || studio.path() != "/" => {
                Some("its `studio_url` is `https://` and the host that people use, without a path")
            }
            () if (studio.scheme() == "http") != without_https => {
                Some("its `studio_url` has `https://`, and `http://` only with `without_https`")
            }
            () if self.people.is_empty() => Some("without `people` nobody gets in"),
            () => self
                .people
                .iter()
                .find_map(|it| unclear(&it.roles, it.tenant.as_deref(), it.all_tenants)),
        }
    }
}

impl Operator {
    fn fault(&self) -> Option<&'static str> {
        let hash = PasswordHash::new(&self.password);
        let is_hash = hash.is_ok_and(|hash| {
            hash.algorithm.as_str() == "argon2id" && hash.hash.is_some() && hash.salt.is_some()
        });
        match () {
            () if self.name.is_empty() => Some("nobody has no name"),
            () if self.name.starts_with("ranvier:") => {
                Some("a name that starts with `ranvier:` belongs to the library")
            }
            () if !is_hash => Some("its `password` is not what `ranvier-studio hash` makes"),
            () => unclear(&self.roles, self.tenant.as_deref(), self.all_tenants),
        }
    }
}
