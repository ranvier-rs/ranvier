//! The service whose executions they are. Its bank never says whether it has
//! paid.

use crate::Result;
use ranvier::startup::{self, Accepted, Finding, Profile, Report, Reviewed};
use ranvier::{Client, Cx, Failure, Flow, Flows, Runner, Service, Store, Workflow};
use ranvier_http::{Server, terminated};
use ranvier_inspector::{Credentials, Inspector};
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
pub(crate) struct Config {
    pub(crate) profile: Profile,
    pub(crate) bank: String,
    /// What somebody answers for, although it does not belong into production.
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
    Ok(format!("we have sent it back: {payment}"))
}

pub(crate) fn refund() -> Workflow<(), u32, String> {
    Flow::new("refund")
        .step("pay", pay)
        .step("tell", tell)
        .build()
}

/// What runs, if the service may start with this configuration.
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

/// The operators have a port of their own, and see how the service ends.
pub(crate) async fn serve<S: Store>(client: &Client<S>, config: &Config) -> Result {
    let operators = std::fs::read_to_string(std::env::var("OPERATORS")?)?;
    let (runner, inspector) = parts(client, config, Credentials::read(&operators)?)?;
    let operations = Server::bind(([127, 0, 0, 1], 9090), inspector)?;
    client.start(&refund(), "refund-1", &30).await?;
    let service = Service::new().runner(runner).last(operations);
    Ok(service.run(terminated()).await?)
}
