//! The Inspector entry of `docs/KNOWN_ISSUES.md`. 0.59 is not fixed any more;
//! the test passes because `serve` still listens on every address.
#![cfg(target_os = "linux")] // where all of 127.0.0.0/8 is local

use ranvier_core::schematic::Schematic;
use ranvier_inspector::Inspector;
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

/// Whether an Inspector answers on an address other than `127.0.0.1`.
async fn answers_elsewhere(configure: fn(Inspector) -> Inspector) -> bool {
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);
    let inspector = configure(Inspector::new(Schematic::new("known-issues"), port));
    let server = tokio::spawn(inspector.serve());
    let mut started = false;
    for _ in 0..200 {
        started = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok();
        if started {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(started, "the Inspector did not start");
    // Without credentials: the development profile asks for none.
    let elsewhere = reqwest::get(format!("http://127.0.0.2:{port}/schematic"))
        .await
        .is_ok_and(|response| response.status().is_success());
    server.abort();
    elsewhere
}

#[tokio::test]
async fn serve_listens_on_every_address_unless_it_is_given_one() {
    assert!(answers_elsewhere(|inspector| inspector).await);
    assert!(
        !answers_elsewhere(|inspector| {
            inspector.with_bind_address(IpAddr::V4(Ipv4Addr::LOCALHOST))
        })
        .await
    );
}
