// Generated from docs/04_tutorials/tutorial_observability.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/04_tutorials/tutorial_observability.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
use ranvier_macros::transition;
use ranvier_runtime::Axon;

#[transition]
async fn handle_request(
    _input: (),
    _resources: &(),
    bus: &mut Bus,
) -> Outcome<String, String> {
    // `#[transition]` does not accept `#[instrument]`; open the span in the body
    let _span = tracing::info_span!("handle_request").entered();
    // Emit a structured span event — visible in Jaeger/Tempo
    tracing::info!(
        route = "/",
        status = 200,
        "request processed"
    );
    Outcome::Next("Hello with tracing!".to_string())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // fmt subscriber — outputs to console in dev
    // In prod, swap for OTLP exporter via opentelemetry-otlp crate
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive("info".parse()?)
        )
        .init();

    let circuit = Axon::<(), (), String>::new("main").then(handle_request);

    println!("Service running on http://127.0.0.1:3000");
    println!("Set OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4317 to send traces to Collector");

    Ranvier::http::<()>()
        .bind("127.0.0.1:3000")
        .route("/", circuit)
        .run(())
        .await
        .map_err(|e| anyhow::anyhow!("{}", e))?;

    Ok(())
}
}
