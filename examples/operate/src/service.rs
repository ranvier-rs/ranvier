//! The service whose executions they are. Its bank never says whether it has
//! paid.

use crate::Result;
use ranvier::startup::{self, Accepted, Finding, Profile, Report, Reviewed};
use ranvier::{Client, Cx, Failure, Flow, Flows, Runner, Store, Workflow};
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

/// The runner, if the service may start with this configuration.
pub(crate) fn runner<S: Store>(
    client: &Client<S>,
    config: &Config,
) -> std::result::Result<Runner<S, ()>, Report> {
    let runner = Runner::new(client, (), Flows::new().with(refund()));
    startup::check(config.profile, &[&runner, config], &config.accepted)?;
    Ok(runner)
}

pub(crate) async fn serve<S: Store>(client: &Client<S>, config: &Config) -> Result {
    let runner = runner(client, config)?;
    client.start(&refund(), "refund-1", &30).await?;
    let ctrl_c = async { _ = tokio::signal::ctrl_c().await };
    Ok(runner.run(ctrl_c).await?)
}
