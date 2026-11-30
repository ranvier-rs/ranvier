// Generated from docs/05_operations/http3_deployment_guide.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/05_operations/http3_deployment_guide.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::Axon;
fn load_certs(_path: &str) -> Vec<Vec<u8>> { todo!() }
fn load_key(_path: &str) -> Vec<u8> { todo!() }
fn hello_circuit() -> Axon<(), String, String> { todo!() }
use std::net::SocketAddr;
use ranvier_http::http3::Http3Config;
use ranvier_http::prelude::*;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let http_addr: SocketAddr = "0.0.0.0:8080".parse()?;
    let h3_addr: SocketAddr = "0.0.0.0:8443".parse()?;

    // 1. Load your TLS certificates (REQUIRED for QUIC)
    let cert_chain = load_certs("path/to/fullchain.pem");
    let private_key = load_key("path/to/privkey.pem");

    let h3_config = Http3Config::new(h3_addr, cert_chain, private_key);

    Ranvier::http::<()>()
        .bind(http_addr.to_string())
        
        // Use `enable_http3` to spawn the QUIC listener on `run()`
        .enable_http3(h3_config)
        
        // Automatically injects `Alt-Svc: h3=":8443"; ma=86400`
        // into all TCP responses to advertise QUIC
        .alt_svc_h3(h3_addr.port())
        
        .get("/hello", hello_circuit())
        .run(())
        .await
        .map_err(|e| e.into())
}
}

// docs/05_operations/http3_deployment_guide.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use std::net::SocketAddr;
use ranvier_http::http3::Http3Config;
fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
let bind_addr: SocketAddr = "127.0.0.1:8443".parse()?;
let h3_config = Http3Config::generate_self_signed(bind_addr)?;
Ok(())
}
}
