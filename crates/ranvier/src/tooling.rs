//! Commands for the binary of an application: what only a build that has the
//! types can say about the executions that are there.
//!
//! ```no_run
//! # use ranvier::{Flows, MemoryStore, StoreError};
//! # fn flows() -> Flows<()> { Flows::new() }
//! # async fn open_store() -> Result<MemoryStore, StoreError> { Ok(MemoryStore::new()) }
//! # async fn serve() -> std::process::ExitCode { std::process::ExitCode::SUCCESS }
//! # async fn application() -> std::process::ExitCode {
//! let args = std::env::args().skip(1);
//! if let Some(code) = ranvier::tooling::run(args, &flows(), open_store).await {
//!     return code;
//! }
//! serve().await
//! # }
//! ```
//!
//! - `plans` writes the definitions as JSON, with their versions and
//!   fingerprints. It does not open the store, so that it works where there is
//!   no database.
//! - `check` says which executions that have not ended could not go on with
//!   these definitions, see [`Client::check`]. `--skip NAME` leaves a workflow
//!   out. It ends with 1 if there is one, and with 2 if it cannot say.
//! - `prefer NAME` makes the definition of this build the latest one of its
//!   workflow, see [`Client::prefer`].

use crate::client::Client;
use crate::runner::Flows;
use crate::store::Store;
use serde::Serialize;
use std::error::Error;
use std::io::{self, Write};
use std::process::ExitCode;

/// Does what the first argument says, or gives nothing if it is no command of
/// this module. `args` are those after the name of the program. `open` is
/// called only by a command that needs the store.
pub async fn run<S: Store, A, E: Error>(
    args: impl IntoIterator<Item = String>,
    flows: &Flows<A>,
    open: impl AsyncFnOnce() -> Result<S, E>,
) -> Option<ExitCode> {
    let args: Vec<_> = args.into_iter().collect();
    let mut out = Vec::new();
    let code = answer(&args, flows, open, &mut out).await?;
    let written = io::stdout().write_all(&out);
    Some(match (code, written) {
        (Ok(true), Ok(())) => ExitCode::SUCCESS,
        (Ok(false), Ok(())) => ExitCode::from(1),
        (Err(why), _) => {
            _ = writeln!(io::stderr(), "{why}");
            ExitCode::from(2)
        }
        (_, Err(error)) => {
            _ = writeln!(io::stderr(), "{error}");
            ExitCode::from(2)
        }
    })
}

#[derive(Serialize)]
struct Offer<'a, P> {
    workflow: &'a str,
    version: &'a str,
    fingerprint: String,
    plan: &'a P,
}

/// Whether everything is well, or why nobody can say.
async fn answer<S: Store, A, E: Error>(
    args: &[String],
    flows: &Flows<A>,
    open: impl AsyncFnOnce() -> Result<S, E>,
    out: &mut Vec<u8>,
) -> Option<Result<bool, String>> {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let (command, args) = args.split_first()?;
    Some(match *command {
        "plans" => plans(args, flows, out),
        "check" => check(args, flows, open, out).await,
        "prefer" => prefer(args, flows, open, out).await,
        _ => return None,
    })
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn plans<A>(args: &[&str], flows: &Flows<A>, out: &mut Vec<u8>) -> Result<bool, String> {
    if !args.is_empty() {
        return Err("usage: plans".to_owned());
    }
    let plans = flows.plans();
    let offers = plans.iter().map(|plan| Offer {
        workflow: &plan.name,
        version: plan.version(),
        fingerprint: plan.fingerprint(),
        plan: &**plan,
    });
    let offers: Vec<_> = offers.collect();
    serde_json::to_writer_pretty(&mut *out, &offers).map_err(text)?;
    writeln!(out).map_err(text)?;
    Ok(true)
}

async fn check<S: Store, A, E: Error>(
    args: &[&str],
    flows: &Flows<A>,
    open: impl AsyncFnOnce() -> Result<S, E>,
    out: &mut Vec<u8>,
) -> Result<bool, String> {
    let mut skips = Vec::new();
    for pair in args.chunks(2) {
        let ["--skip", name] = pair else {
            return Err("usage: check [--skip WORKFLOW]...".to_owned());
        };
        skips.push(*name);
    }
    let client = Client::new(open().await.map_err(text)?).across_tenants();
    let mut misfits = client.check(flows).await.map_err(text)?;
    misfits
        .unfit
        .retain(|unfit| !skips.contains(&&*unfit.workflow));
    for unfit in &misfits.unfit {
        writeln!(out, "{unfit}").map_err(text)?;
    }
    let (fit, unfit) = (misfits.fit, misfits.unfit.len());
    writeln!(out, "{fit} can go on, {unfit} cannot").map_err(text)?;
    Ok(unfit == 0)
}

async fn prefer<S: Store, A, E: Error>(
    args: &[&str],
    flows: &Flows<A>,
    open: impl AsyncFnOnce() -> Result<S, E>,
    out: &mut Vec<u8>,
) -> Result<bool, String> {
    let [name] = args else {
        return Err("usage: prefer WORKFLOW".to_owned());
    };
    let known = flows.named(name);
    let known = known.ok_or_else(|| format!("there is no workflow {name:?}"))?;
    let client = Client::new(open().await.map_err(text)?).across_tenants();
    client.prefer_plan(&known.plan).await.map_err(text)?;
    let (version, fingerprint) = (known.plan.version(), known.plan.fingerprint());
    writeln!(out, "{name} {version} {fingerprint} is preferred").map_err(text)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::{Flow, Workflow, node};
    use crate::step::{Cx, Failure};
    use crate::store::{MemoryStore, StoreError};

    async fn same(_: Cx<()>, value: u32) -> Result<u32, Failure> {
        Ok(value)
    }

    fn workflow(name: &'static str, steps: &[&'static str]) -> Workflow<(), u32, u32> {
        let flow = Flow::<(), u32, u32, u32, node::Start>::new(name).step("a", same);
        let steps = steps.iter();
        steps.fold(flow, |flow, step| flow.step(step, same)).build()
    }

    async fn say(
        args: &[&str],
        flows: &Flows<()>,
        store: Option<&MemoryStore>,
    ) -> Option<(Result<bool, String>, String)> {
        let args: Vec<_> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let mut out = Vec::new();
        let open = async || store.cloned().ok_or(StoreError::Unavailable);
        let answer = answer(&args, flows, open, &mut out).await?;
        Some((answer, String::from_utf8(out).unwrap()))
    }

    #[tokio::test]
    async fn upg_012_the_commands() {
        let flows = Flows::new()
            .with(workflow("w", &[]))
            .with(workflow("v", &[]));
        assert!(say(&[], &flows, None).await.is_none());
        assert!(say(&["serve", "plans"], &flows, None).await.is_none());

        // Without a store.
        let (is_well, plans) = say(&["plans"], &flows, None).await.unwrap();
        assert_eq!(is_well, Ok(true));
        let plans: serde_json::Value = serde_json::from_str(&plans).unwrap();
        assert_eq!(
            (&plans[0]["workflow"], &plans[1]["workflow"]),
            (&"v".into(), &"w".into())
        );
        let fingerprint = workflow("w", &[]).plan.fingerprint();
        let of = |key: &str| plans[1][key].clone();
        assert_eq!(
            (of("version"), of("fingerprint")),
            ("1".into(), fingerprint.into())
        );
        assert_eq!(of("plan")["nodes"][0]["step"]["name"], "a");

        let store = MemoryStore::new();
        let client = Client::new(store.clone());
        let failed = say(&["check"], &flows, None).await.unwrap().0;
        assert_eq!(failed, Err(StoreError::Unavailable.to_string()));
        let empty = say(&["check"], &flows, Some(&store)).await.unwrap();
        assert_eq!(empty, (Ok(true), "0 can go on, 0 cannot\n".into()));
        client.start(&workflow("w", &[]), "e", &1).await.unwrap();
        client.start(&workflow("gone", &[]), "f", &1).await.unwrap();
        let checked = say(&["check"], &flows, Some(&store)).await.unwrap();
        let missing = "gone f: there is no workflow with this name\n1 can go on, 1 cannot\n";
        assert_eq!(checked, (Ok(false), missing.into()));
        let skipped = say(&["check", "--skip", "gone"], &flows, Some(&store)).await;
        assert_eq!(
            skipped.unwrap(),
            (Ok(true), "1 can go on, 0 cannot\n".into())
        );

        // An older definition says so until it is preferred.
        let newer = workflow("v", &["b"]);
        client.start(&workflow("v", &[]), "g", &1).await.unwrap();
        client.start(&newer, "h", &1).await.unwrap();
        let args = ["check", "--skip", "gone"];
        let checked = say(&args, &flows, Some(&store)).await.unwrap().1;
        assert!(
            checked.starts_with("v h: its definition is newer"),
            "{checked}"
        );
        let (is_well, text) = say(&["prefer", "v"], &flows, Some(&store)).await.unwrap();
        assert!(is_well == Ok(true) && text.starts_with("v 1 "), "{text}");
        assert_eq!(say(&args, &flows, Some(&store)).await.unwrap().0, Ok(true));

        for wrong in [
            &["plans", "x"][..],
            &["check", "x"],
            &["check", "--skip"],
            &["prefer"],
            &["prefer", "x"],
        ] {
            assert!(
                say(wrong, &flows, Some(&store)).await.unwrap().0.is_err(),
                "{wrong:?}"
            );
        }
    }
}
