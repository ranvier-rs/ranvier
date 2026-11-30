// Generated from docs/03_guides/quickstart.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/quickstart.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use ranvier::runtime::ClosureTransition;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let hello = Axon::<(), (), String>::new("hello").then(ClosureTransition::new(
        "greet",
        |_input: (), _bus: &mut Bus| Outcome::next("Hello, Ranvier!".to_string()),
    ));

    Ranvier::http()
        .bind("127.0.0.1:3000")
        .route("/", hello)
        .run(())
        .await?;

    Ok(())
}
}

// docs/03_guides/quickstart.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let flow = Axon::<String, String, String>::new("helpdesk")
        .then_fn("validate", |input: String, _bus: &mut Bus| {
            if input == "invalid" {
                Outcome::Fault("invalid request".to_string())
            } else {
                Outcome::Next(input)
            }
        })
        .then_fn("route", |input: String, _bus: &mut Bus| {
            if input == "billing" {
                Outcome::Branch("billing-review".to_string(), None)
            } else {
                Outcome::Next(input)
            }
        });

    for node in &flow.schematic().nodes {
        println!("schematic_node={}", node.label);
    }

    let mut bus = Bus::new();
    let failed = flow.execute_simple("invalid".to_string(), &mut bus).await;
    println!("first_attempt={failed:?}");

    let mut bus = Bus::new();
    let retried = flow.execute_simple("billing".to_string(), &mut bus).await;
    println!("corrected_attempt={retried:?}");

    Ok(())
}
}
