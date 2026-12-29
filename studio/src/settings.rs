//! What the file says that Studio is started with.

use argon2::password_hash::phc::PasswordHash;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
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
    pub(crate) operators: Vec<Operator>,
}

fn address<'de, D: Deserializer<'de>>(from: D) -> Result<Url, D::Error> {
    let text = String::deserialize(from)?;
    // It is not repeated: it could have a password in it.
    text.parse()
        .map_err(|_| D::Error::custom("`url` is no URL"))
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

/// Somebody who can log in.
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

impl Operator {
    /// The headers that say to an Inspector whom Studio acts for.
    pub(crate) fn headers(&self) -> [(&'static str, String); 3] {
        let encoded = |text: &str| utf8_percent_encode(text, NON_ALPHANUMERIC).to_string();
        let roles: Vec<_> = self.roles.iter().map(|role| encoded(role)).collect();
        let tenant = self.tenant.as_deref().map_or("*".to_owned(), encoded);
        [
            ("ranvier-for", encoded(&self.name)),
            ("ranvier-for-tenant", tenant),
            ("ranvier-for-roles", roles.join(",")),
        ]
    }
}

impl Service {
    /// The header that every request to it has.
    pub(crate) fn token(&self) -> Result<HeaderValue, String> {
        let file = self.token_file.display();
        let token = std::fs::read_to_string(&self.token_file);
        let token = token.map_err(|error| format!("{file}: {error}"))?;
        let token = token.trim();
        let mut token = match HeaderValue::from_str(&format!("Bearer {token}")) {
            Ok(value) if !token.is_empty() => value,
            _ => return Err(format!("{file}: this is no token")),
        };
        token.set_sensitive(true);
        Ok(token)
    }

    fn fault(&self) -> Option<&'static str> {
        let Self { name, url, .. } = self;
        let is_strange = |c: char| !c.is_ascii_alphanumeric() && !"-_.".contains(c);
        let is_plain = url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none();
        let host = url.host_str().unwrap_or_default();
        let ip = host.trim_matches(['[', ']']).parse::<IpAddr>();
        let is_here = host == "localhost" || ip.is_ok_and(|ip| ip.is_loopback());
        match () {
            // It is in the address of its pages.
            () if name.is_empty() || name.contains(is_strange) || name.starts_with('.') => {
                Some("a name has letters, digits, `-`, `_` and `.` only")
            }
            () if !["http", "https"].contains(&url.scheme()) || !is_plain => {
                Some("its `url` is `https://`, a host and maybe a path, without a password")
            }
            () if url.scheme() == "http" && !is_here && !self.unencrypted => Some(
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
        Ok(settings)
    }

    fn check(&self) -> Result<(), String> {
        if self.services.is_empty() || self.operators.is_empty() {
            return Err("it needs a service and an operator".to_owned());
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
        Ok(())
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
            () if self.tenant.is_some() == self.all_tenants => {
                Some("it needs either a `tenant` or `\"all_tenants\": true`")
            }
            () if self.roles.iter().any(|role| role.contains(',')) => Some("a role has no comma"),
            () => None,
        }
    }
}
