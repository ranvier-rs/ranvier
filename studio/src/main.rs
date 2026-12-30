//! Studio: people look after the executions of several services in a browser.
//!
//! It has no database and nothing of its own to operate: it asks the `ranvier-inspector` of
//! every service, in the name of whoever is logged in. What somebody does with it is in the
//! journals under their name, with the credential of Studio as the `via`.

mod login;
mod provider;
mod services;
mod sessions;
mod settings;
#[cfg(test)]
mod tests;

use clap::{Parser, Subcommand};
use login::{IDLE, Login, Person};
use provider::Provider;
use ranvier_http::http::header::CACHE_CONTROL;
use ranvier_http::{
    BodyLimit, Endpoint, NoContent, OwnSite, RateLimit, Route, Routes, SafeHeaders, Server,
    TimeLimit, Tls, terminated,
};
use services::Services;
use sessions::Sessions;
use settings::Settings;
use std::error::Error;
use std::io::{IsTerminal, Read};
use std::mem::take;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
use tower_http::services::ServeDir;
use tower_sessions::cookie::SameSite;
use tower_sessions::{Expiry, SessionManagerLayer};

/// A browser takes this name only over HTTPS and from this host itself.
pub(crate) const COOKIE: &str = "__Host-ranvier-studio";
const PLAIN_COOKIE: &str = "ranvier-studio";
/// The same for whoever is at the pages of the provider.
pub(crate) const IN_BETWEEN: &str = "__Host-ranvier-studio-login";
pub(crate) const PLAIN_IN_BETWEEN: &str = "ranvier-studio-login";

/// So many times can somebody at one address begin or finish logging in with the provider, which
/// is asked each time.
const ELSEWHERE: (u32, Duration) = (60, Duration::from_secs(10 * 60));

/// The operations of several services in a browser
#[derive(Debug, Parser)]
#[command(version)]
struct Cli {
    /// The file with the services and the operators
    #[arg(long, env = "RANVIER_STUDIO_CONFIG", default_value = "studio.json")]
    config: PathBuf,
    /// The folder with the pages
    #[arg(long, env = "RANVIER_STUDIO_WEB", default_value = "studio/web/dist")]
    web: PathBuf,
    #[command(subcommand)]
    what: Option<What>,
}

#[derive(Debug, Subcommand)]
enum What {
    /// Reads a password, and writes what the file has for it
    Hash,
    /// Reads the file and the tokens, and says what is wrong with them
    Check,
}

/// What the handlers need.
pub(crate) struct Studio {
    login: Login,
    provider: Option<Provider>,
    services: Services,
}

impl Studio {
    /// Reads the tokens and the secret that the settings name.
    fn new(settings: &mut Settings) -> Result<Self, String> {
        Ok(Self {
            login: Login::new(take(&mut settings.operators)),
            provider: settings.provider.take().map(Provider::new).transpose()?,
            services: Services::new(take(&mut settings.services))?,
        })
    }

    /// Whether the provider is there, if there is to be one.
    async fn greeting(&self) -> Option<Result<(), String>> {
        Some(self.provider.as_ref()?.greet().await)
    }
}

fn api() -> Routes<Studio> {
    let route = |id: &str, path: &str, summary: &str| Route::new(path).id(id).summary(summary);
    let elsewhere = Routes::new()
        .post(
            route("beginLogin", "/logins", "Begin to log in with the provider")
                .refuses(404, "there is none")
                .refuses(502, "it does not answer"),
            provider::begin,
        )
        .post(
            route(
                "finishLogin",
                "/logins/answer",
                "Log in with what the provider has said",
            )
            .refuses(400, "this browser has not begun it, or too long ago")
            .refuses(403, "the file does not let them in")
            .refuses(404, "there is none")
            .refuses(502, "it does not answer, or not to this"),
            provider::finish,
        )
        .policy(RateLimit::by_address(ELSEWHERE.0, ELSEWHERE.1));
    let public = Routes::new()
        .get(
            route("howToLogIn", "/logins", "How people log in here"),
            provider::ways,
        )
        .nest("/", elsewhere)
        .post(
            route("logIn", "/session", "Log in")
                .refuses(401, "the name or the password is wrong")
                .refuses(429, "there were too many wrong passwords"),
            login::log_in,
        )
        .delete(route("logOut", "/session", "Log out"), login::log_out)
        .policy(TimeLimit(Duration::from_secs(30)));
    let private = Routes::new()
        .get(route("whoAmI", "/session", "Who is logged in"), login::who)
        .get(
            route("listServices", "/services", "What there is to look after"),
            services::list,
        )
        .any(
            // The document of the Inspector describes it.
            Route::new("/services/{service}/v1/{*rest}").internal(),
            services::hand_on,
        )
        .require::<Person>();
    Routes::new()
        .nest("/api", Routes::new().nest("/", public).nest("/", private))
        .policy(SafeHeaders::new().with(CACHE_CONTROL, "no-store"))
        .policy(BodyLimit(2 << 20))
}

fn routes(studio: Arc<Studio>, web: &Path, with_https: bool) -> Endpoint {
    let sessions = SessionManagerLayer::new(Sessions::default())
        .with_name(if with_https { COOKIE } else { PLAIN_COOKIE })
        .with_secure(with_https)
        .with_http_only(true)
        .with_same_site(SameSite::Strict)
        .with_path("/")
        .with_expiry(Expiry::OnInactivity(IDLE.try_into().unwrap_or_default()));
    // The browser asks each time whether a page is still the same.
    let pages = Routes::new()
        .service("/", ServeDir::new(web))
        .policy(SafeHeaders::new().with(CACHE_CONTROL, "no-cache"));
    Routes::new()
        .get(Route::new("/healthz").internal(), async || NoContent)
        .nest("/", api().layer(sessions))
        .nest("/", pages)
        .policy(SafeHeaders::new())
        .policy(OwnSite::only())
        .with_state(studio)
}

async fn serve(mut settings: Settings, web: &Path) -> Result<(), Box<dyn Error>> {
    if !web.join("index.html").is_file() {
        return Err(format!("{}: there are no pages", web.display()).into());
    }
    let studio = Arc::new(Studio::new(&mut settings)?);
    if settings.without_https && !settings.listen.ip().is_loopback() {
        tracing::warn!("without HTTPS, whoever is in between reads the passwords");
    }
    let its = studio.clone();
    tokio::spawn(async move {
        // It may come back later, and there may be operators with passwords.
        if let Some(Err(why)) = its.greeting().await {
            tracing::error!(why, "the provider cannot be used");
        }
    });
    let endpoint = routes(studio, web, !settings.without_https);
    let mut server =
        Server::bind(settings.listen, endpoint)?.trust_proxies(settings.trust_proxies)?;
    if let Some(files) = settings.tls {
        server = server.tls(Tls::files(files.certificate, files.key)?);
    }
    tracing::info!(address = %server.address(), "Studio is there");
    Ok(server.run(terminated()).await?)
}

async fn run(cli: Cli) -> Result<(), Box<dyn Error>> {
    match cli.what {
        None => serve(Settings::read(&cli.config)?, &cli.web).await,
        Some(What::Check) => {
            Studio::new(&mut Settings::read(&cli.config)?)?;
            Ok(())
        }
        Some(What::Hash) => {
            let mut password = String::new();
            // More than a password can have is not one.
            let input = std::io::stdin().take(64 << 10);
            { input }.read_to_string(&mut password)?;
            let hash = login::hash(password.trim_end_matches(['\r', '\n']))?;
            #[expect(clippy::print_stdout, reason = "that is what it is for")]
            {
                println!("{hash}");
            }
            Ok(())
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let is_read = std::io::stderr().is_terminal();
    let log = tracing_subscriber::fmt().with_writer(std::io::stderr);
    log.with_ansi(is_read).init();
    match run(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}
