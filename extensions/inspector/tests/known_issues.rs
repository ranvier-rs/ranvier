//! The Inspector entry of `docs/KNOWN_ISSUES.md`. 0.59 is not fixed any more;
//! the tests pass because `serve` still listens on every address, and because
//! the development profile still asks for no credentials.
#![cfg(target_os = "linux")] // where all of 127.0.0.0/8 is local

use ranvier_core::schematic::Schematic;
use ranvier_inspector::{
    Inspector, InterventionError, StateInspector, StateQueryError, StateSnapshot,
};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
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

/// Notes the jumps that somebody wrote into a journal.
#[derive(Default)]
struct Journal(Mutex<Vec<String>>);

#[async_trait::async_trait]
impl StateInspector for Journal {
    async fn get_state(&self, _: &str) -> Result<StateSnapshot, StateQueryError> {
        Err(StateQueryError::NotConfigured)
    }

    async fn force_resume(
        &self,
        trace_id: &str,
        target_node: &str,
        _: Option<serde_json::Value>,
        _: Option<u64>,
    ) -> Result<u64, InterventionError> {
        let jump = format!("{trace_id} to {target_node}");
        self.0.lock().unwrap().push(jump);
        Ok(1)
    }
}

/// What a page of another site gets that sends an execution to another step,
/// from a browser on the machine of an Inspector that listens on `127.0.0.1`
/// only: whether the browser lets it, the status, and the jumps in the journal.
async fn jump_from_another_site(configure: fn(Inspector) -> Inspector) -> (bool, u16, Vec<String>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let journal = Arc::new(Journal::default());
    let inspector = Inspector::new(Schematic::new("known-issues"), port)
        .with_mode("dev")
        .with_state_inspector(journal.clone());
    let server = tokio::spawn(configure(inspector).serve_with_listener(listener));

    let url = format!("http://127.0.0.1:{port}/api/v1/state/order-1/resume");
    let site = "https://elsewhere.example";
    let client = reqwest::Client::new();
    let preflight = client
        .request(reqwest::Method::OPTIONS, &url)
        .header("origin", site)
        .header("access-control-request-method", "POST")
        .header("access-control-request-headers", "content-type")
        .send()
        .await
        .unwrap();
    let allowed = preflight
        .headers()
        .get("access-control-allow-origin")
        .is_some_and(|origin| origin == "*" || origin == site);
    let answer = client
        .post(&url)
        .header("origin", site)
        .json(&serde_json::json!({ "target_node": "ship", "force": true }))
        .send()
        .await
        .unwrap();
    server.abort();
    let jumps = journal.0.lock().unwrap().clone();
    (allowed, answer.status().as_u16(), jumps)
}

#[tokio::test]
async fn the_development_profile_lets_anyone_write_unless_it_has_a_token() {
    assert_eq!(
        jump_from_another_site(|inspector| inspector).await,
        (true, 200, vec!["order-1 to ship".to_owned()])
    );
    let (_, status, jumps) =
        jump_from_another_site(|inspector| inspector.with_bearer_token("a-long-random-token"))
            .await;
    assert_eq!((status, jumps), (401, vec![]));
}
