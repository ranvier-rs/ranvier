//! The service whose executions they are. Its bank never says whether it has
//! paid.

use crate::Result;
use ranvier::startup::{self, Accepted, Finding, Profile, Report, Reviewed};
use ranvier::{Client, Cx, Failure, Flow, Flows, Runner, Service, Store, Workflow};
use ranvier_audit::Log;
use ranvier_http::{Server, terminated};
use ranvier_inspector::{Credentials, Inspector};
use ranvier_observe::{Observe, Telemetry};
use serde::Deserialize;
use std::path::Path;
use tokio::sync::oneshot;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::prelude::*;

#[derive(Deserialize)]
pub(crate) struct Config {
    pub(crate) profile: Profile,
    pub(crate) bank: String,
    /// Settings that do not belong in production, but that somebody takes responsibility for.
    #[serde(default)]
    pub(crate) accepted: Vec<Accepted>,
}

impl Config {
    pub(crate) fn read(path: impl AsRef<Path>) -> Result<Self> {
        Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
    }
}

/// The service knows best what is wrong with its own configuration.
impl Reviewed for Config {
    fn review(&self) -> Vec<Finding> {
        let what = "refunds go to the test bank and reach nobody";
        let is_test = self.bank.contains("test");
        is_test
            .then_some(Finding::fatal("test-bank", what))
            .into_iter()
            .collect()
    }
}

async fn pay(_: Cx<()>, _: u32) -> std::result::Result<String, Failure> {
    Err(Failure::unknown("the bank did not answer"))
}

async fn tell(_: Cx<()>, payment: String) -> std::result::Result<String, Failure> {
    tracing::info!(monotonic_counter.letters = 1, language = "en");
    Ok(format!("we have sent it back: {payment}"))
}

pub(crate) fn refund() -> Workflow<(), u32, String> {
    Flow::new("refund")
        .step("pay", pay)
        .step("tell", tell)
        .build()
}

/// What runs, if this configuration allows the service to start.
pub(crate) fn parts<S: Store>(
    client: &Client<S>,
    config: &Config,
    operators: Credentials,
) -> std::result::Result<(Runner<S, ()>, Inspector<S>), Report> {
    let runner = Runner::new(client, (), Flows::new().with(refund()));
    let inspector = Inspector::new(client, operators).runner(runner.handle());
    let parts: [&dyn Reviewed; 3] = [&runner, &inspector, config];
    startup::check(config.profile, &parts, &config.accepted)?;
    Ok((runner, inspector))
}

/// The logs of the service, together with its traces and metrics.
fn telemetry() -> Result<Telemetry> {
    let mut observe = Observe::new("refunds").hide(["account"]);
    if let Ok(collector) = std::env::var("COLLECTOR") {
        observe = observe.send_to(collector);
    }
    let telemetry = observe.start()?;
    let log = tracing_subscriber::fmt::layer().with_filter(LevelFilter::INFO);
    let all = tracing_subscriber::registry().with(log);
    all.with(telemetry.layer().with_filter(LevelFilter::INFO))
        .try_init()?;
    Ok(telemetry)
}

/// The operators have a port of their own, and can watch the service shut down. What they do
/// is recorded, and is still sealed after that.
pub(crate) async fn serve<S: Store>(client: &Client<S>, config: &Config, audit: Log) -> Result {
    let telemetry = telemetry()?;
    telemetry.watch(client);
    let operators = std::fs::read_to_string(std::env::var("OPERATORS")?)?;
    let (runner, inspector) = parts(client, config, Credentials::read(&operators)?)?;
    let numbers = telemetry.clone();
    let inspector = inspector
        .audited(audit.clone())
        .metrics(move || numbers.prometheus());
    let operations = Server::bind(([127, 0, 0, 1], 9090), inspector)?;
    client.start(&refund(), "refund-1", &30).await?;

    let (serves, ends) = oneshot::channel::<()>();
    let seals = tokio::spawn(audit.run(async { _ = ends.await }));
    let service = Service::new().runner(runner).last(operations);
    let ended = service.run(terminated()).await;
    drop(serves);
    seals.await?;
    telemetry.shutdown().await?;
    Ok(ended?)
}
