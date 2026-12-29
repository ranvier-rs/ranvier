//! Studio: people look after the executions of several services in a browser.
//!
//! It has no database and nothing of its own to operate: it asks the `ranvier-inspector` of
//! every service, in the name of whoever is logged in. What somebody does with it is in the
//! journals under their name, with the credential of Studio as the `via`.

mod login;
mod services;
mod sessions;
mod settings;
#[cfg(test)]
mod tests;

use clap::{Parser, Subcommand};
use login::{IDLE, Login, Person};
use ranvier_http::http::header::CACHE_CONTROL;
use ranvier_http::{
    BodyLimit, Endpoint, NoContent, OwnSite, Route, Routes, SafeHeaders, Server, TimeLimit, Tls,
    terminated,
};
use services::Services;
use sessions::Sessions;
use settings::Settings;
use std::error::Error;
use std::io::{IsTerminal, Read};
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
    services: Services,
}

fn api() -> Routes<Studio> {
    let route = |id: &str, path: &str, summary: &str| Route::new(path).id(id).summary(summary);
    let public = Routes::new()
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

fn routes(studio: Studio, web: &Path, with_https: bool) -> Endpoint {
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
        .with_state(Arc::new(studio))
}

async fn serve(settings: Settings, web: &Path) -> Result<(), Box<dyn Error>> {
    if !web.join("index.html").is_file() {
        return Err(format!("{}: there are no pages", web.display()).into());
    }
    let studio = Studio {
        login: Login::new(settings.operators),
        services: Services::new(settings.services)?,
    };
    if settings.without_https && !settings.listen.ip().is_loopback() {
        tracing::warn!("without HTTPS, whoever is in between reads the passwords");
    }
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
            Services::new(Settings::read(&cli.config)?.services)?;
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
