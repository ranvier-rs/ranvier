//! A small shop with everything that a service needs around its workflows: a database with
//! encrypted journals, an API and pages that use it, operators, an audit log, traces, and an
//! end in the right order. How to start it is in the `README.md` next to it.

mod api;
mod bank;
mod config;
mod order;
#[cfg(test)]
mod tests;

use api::{Api, routes};
use bank::{Bank, test_bank};
use config::{Config, Reason};
use order::{Shop, flows, order};
use ranvier::{Client, PgStore, Runner, Service, startup, tooling};
use ranvier_audit::Log;
use ranvier_http::{Health, Server, terminated};
use ranvier_inspector::{Credentials, Inspector};
use ranvier_observe::{Observe, Telemetry};
use sqlx::{AssertSqlSafe, PgPool};
use std::process::ExitCode;
use tokio::sync::oneshot;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::prelude::*;

/// What is in the database next to the journals. Two processes that start at the same time
/// do it one after another.
const TABLES: &str = "
    SELECT pg_advisory_xact_lock(1), set_config('client_min_messages', 'warning', true);
    CREATE SCHEMA IF NOT EXISTS \"{schema}\";
    CREATE TABLE IF NOT EXISTS item (
        name  text PRIMARY KEY,
        cents int8 NOT NULL,
        stock int4 NOT NULL CHECK (stock >= 0)
    );
    INSERT INTO item VALUES ('atlas', 4900, 100), ('globe', 12900, 3), ('map', 900, 1000)
        ON CONFLICT DO NOTHING;
    CREATE TABLE IF NOT EXISTS to_pack (
        id      text PRIMARY KEY,
        item    text NOT NULL,
        count   int4 NOT NULL,
        address text NOT NULL,
        since   timestamptz NOT NULL DEFAULT now()
    )";

/// The log of the service, and next to it the traces and numbers.
fn telemetry(config: &Config) -> Result<Telemetry, Reason> {
    let mut observe = Observe::new("shop");
    if let Some(collector) = &config.collector {
        observe = observe.send_to(collector);
    }
    let telemetry = observe.start()?;
    let log = tracing_subscriber::fmt::layer().with_writer(std::io::stderr);
    tracing_subscriber::registry()
        .with(log.with_filter(LevelFilter::INFO))
        .with(telemetry.layer().with_filter(LevelFilter::INFO))
        .try_init()?;
    Ok(telemetry)
}

/// Everything that runs. The servers have their addresses already.
struct Parts {
    service: Service,
    client: Client<PgStore>,
    log: Log,
    shop: std::net::SocketAddr,
    operators: std::net::SocketAddr,
}

async fn parts(config: &Config, pool: PgPool, telemetry: &Telemetry) -> Result<Parts, Reason> {
    let tables = AssertSqlSafe(TABLES.replace("{schema}", &config.schema));
    sqlx::raw_sql(tables).execute(&pool).await?;
    let secrets = &config.secrets;
    let store = PgStore::create(pool.clone(), "journal").await?;
    let client = Client::new(config.encrypt(store)?);
    client.require_encryption().await?;
    let log = Log::create(pool.clone(), "journal", config.seal()?).await?;

    let shop = Shop {
        bank: Bank::new(config.bank.clone(), secrets.text("bank.token")?)?,
        client: client.clone(),
    };
    let runner = Runner::new(&client, shop, flows(config.bank_attempts));
    let operators = Credentials::read(&secrets.text("operators.json")?)?;
    let inspector = Inspector::new(&client, operators).runner(runner.handle());
    startup::check(config.profile, &[&runner, &inspector], &[])?;

    let health = Health::new()
        .check("store", client.clone())
        .check("runner", runner.handle());
    let order = order(config.bank_attempts);
    let api = Api::new(
        pool,
        client.clone(),
        order,
        &secrets.text("warehouse.token")?,
    );
    let routes = routes(config.pages.clone())?
        .policy(telemetry.requests())
        .nest("/", health.routes());
    let shop = Server::bind(config.listen, routes.with_state(api.into()))?.health(&health);
    let numbers = telemetry.clone();
    let inspector = inspector
        .audited(log.clone())
        .metrics(move || numbers.prometheus());
    let operators = Server::bind(config.operators, inspector)?;
    Ok(Parts {
        client,
        log,
        shop: shop.address(),
        operators: operators.address(),
        service: Service::new().server(shop).runner(runner).last(operators),
    })
}

/// The operators see how the service ends, and what they do is sealed also after that.
async fn serve(config: &Config) -> Result<(), Reason> {
    let telemetry = telemetry(config)?;
    let pool = config.pool().await?;
    let parts = parts(config, pool, &telemetry).await?;
    telemetry.watch(&parts.client);
    tracing::info!(shop = %parts.shop, operators = %parts.operators, "the shop is open");

    let (serves, ends) = oneshot::channel::<()>();
    let seals = tokio::spawn(parts.log.run(async { _ = ends.await }));
    let ended = parts.service.run(terminated()).await;
    drop(serves);
    seals.await?;
    telemetry.shutdown().await?;
    Ok(ended?)
}

/// For a look at what is there: it creates nothing.
async fn open(config: &Config) -> Result<PgStore, Reason> {
    let store = PgStore::open(config.pool().await?, "journal").await?;
    config.encrypt(store)
}

const HELP: &str =
    "say nothing to open the shop, or: secrets | test-bank | plans | check | prefer <workflow>";

async fn run(args: Vec<String>) -> Result<ExitCode, Reason> {
    let config = Config::read()?;
    match args.first().map(String::as_str) {
        None => serve(&config).await?,
        Some("secrets") => config.secrets.write()?,
        Some("test-bank") => {
            let bank = test_bank(config.secrets.text("bank.token")?);
            Server::bind(config.listen, bank)?.run(terminated()).await?;
        }
        // `plans`, `check` and `prefer`.
        Some(_) => {
            let open = async || open(&config).await;
            let done = tooling::run(args, &flows(config.bank_attempts), open).await;
            return done.ok_or(HELP.into());
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()).await {
        Ok(code) => code,
        Err(error) => {
            #[expect(clippy::print_stderr, reason = "there may be no log yet")]
            {
                eprintln!("{error}");
            }
            ExitCode::FAILURE
        }
    }
}
