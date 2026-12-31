use super::service::{parts, refund};
use super::*;
use ranvier::{End, Flow, Flows, MemoryStore, Outcome, Runner};
use ranvier_http::http::Request;
use ranvier_http::{Body, Endpoint};
use ranvier_inspector::{Credential, Credentials};
use serde_json::{Value, json};
use std::future::pending;
use std::time::Duration;

/// The two people of these tests, and the bank does not answer.
struct Desk {
    client: Client<MemoryStore>,
    kim: Client<MemoryStore>,
    lee: Client<MemoryStore>,
    /// The same over HTTP.
    operations: Endpoint,
}

const KIM: &str = "a-token-for-the-tests-of-kim-only";
const LEE: &str = "a-token-for-the-tests-of-lee-only";

fn operators() -> Credentials {
    let all = [(KIM, "kim"), (LEE, "lee")].map(|(token, name)| {
        let mut caller = Caller::new(name);
        caller.roles.push("operator".to_owned());
        Credential::new(token, caller).all_tenants()
    });
    Credentials::new(all).unwrap()
}

fn config(more: &str) -> Config {
    let text = format!(r#"{{"profile": "production", "bank": "b" {more}}}"#);
    serde_json::from_str(&text).unwrap()
}

async fn desk() -> Desk {
    let client = Client::new(MemoryStore::new());
    client.start(&refund(), "r-1", &30).await.unwrap();
    // The memory is not for production.
    let mut config = config("");
    config.profile = Default::default();
    let (runner, inspector) = parts(&client, &config, operators()).unwrap();
    tokio::spawn(runner.run(pending()));
    client.wait(&refund(), "r-1").await.unwrap();
    Desk {
        kim: client.by(Caller::new("kim")),
        lee: client.by(Caller::new("lee")),
        client,
        operations: inspector.into(),
    }
}

const APPROVE: &str = r#""approve""#;

#[tokio::test(start_paused = true)]
async fn a_value_of_the_wrong_type_is_given_again() {
    let Desk {
        client, kim, lee, ..
    } = desk().await;
    let pay = |value: &str| {
        format!(r#"{{"settle": {{"step": "pay", "decision": {{"happened": {value}}}}}}}"#)
    };
    // The next step expects a string.
    act(&kim, "r-1", &pay("7"), "the bank has it")
        .await
        .unwrap();
    act(&lee, "r-1", APPROVE, "").await.unwrap();
    client.wait(&refund(), "r-1").await.unwrap();
    let text = list(&kim, Some("refund")).await.unwrap();
    let why = "this build cannot read a value the step needs";
    assert_eq!(text, format!("refund r-1: tell: {why}\n"));

    act(&kim, "r-1", &pay(r#""p-7""#), "with quotes")
        .await
        .unwrap();
    act(&lee, "r-1", APPROVE, "").await.unwrap();
    let end = client.wait(&refund(), "r-1").await.unwrap();
    let told = "we have sent it back: p-7".to_owned();
    assert_eq!(end, Outcome::Ended(End::Completed(told)));
}

#[tokio::test(start_paused = true)]
async fn two_people_decide_over_http() {
    let Desk {
        client, operations, ..
    } = desk().await;
    let ask = async |token: &str, path: &str, body: Option<Value>| {
        let request = Request::builder().uri(path);
        let request = request.header("authorization", format!("Bearer {token}"));
        let request = match body {
            None => request.body(Body::empty()),
            Some(body) => request
                .method("POST")
                .header("content-type", "application/json")
                .body(body.to_string().into()),
        };
        let mut answer = operations.ask(request.unwrap()).await;
        let body = answer.body_mut().read(1 << 20).await.unwrap();
        assert!(answer.status().is_success(), "{path}: {body:?}");
        serde_json::from_slice::<Value>(&body).unwrap()
    };
    let held = ask(KIM, "/v1/executions?state=held", None).await;
    let revision = &held["items"][0]["revision"];
    let paid = json!({"kind": "happened", "step": "pay", "value": "p-7"});
    let decided = json!({"revision": revision, "action": paid, "reason": "the bank has it"});
    let path = "/v1/executions/r-1/actions";
    let proposed = ask(KIM, path, Some(decided)).await;
    assert_eq!(proposed["outcome"], "proposed");
    let approve = json!({"revision": proposed["revision"], "action": {"kind": "approve"}});
    assert_eq!(ask(LEE, path, Some(approve)).await["outcome"], "applied");
    let end = client.wait(&refund(), "r-1").await.unwrap();
    let told = "we have sent it back: p-7".to_owned();
    assert_eq!(end, Outcome::Ended(End::Completed(told)));
}

/// The workflow was removed from the service, but one execution was left behind.
#[tokio::test(start_paused = true)]
async fn an_execution_that_no_code_goes_on_with() {
    let client = Client::new(MemoryStore::new());
    let old = Flow::<(), u32, _, _, _>::new("refund").step("mail", async |_, it| Ok(it));
    let old = old.build();
    client.start(&old, "r-0", &30).await.unwrap();
    let flows = Flows::new().with(refund());
    tokio::spawn(Runner::new(&client, (), flows).run(pending()));
    tokio::time::sleep(Duration::from_secs(120)).await;
    let kim = client.by(Caller::new("kim"));
    assert!(list(&kim, None).await.unwrap().starts_with("refund r-0"));

    let close = r#""close""#;
    let said = act(&kim, "r-0", close, "paid by hand").await.unwrap();
    assert_eq!(said, "somebody else has to approve it");
    let lee = client.by(Caller::new("lee"));
    act(&lee, "r-0", APPROVE, "").await.unwrap();
    assert_eq!(list(&kim, None).await.unwrap(), "");
    let end = client.wait(&old, "r-0").await.unwrap();
    assert!(matches!(end, Outcome::Ended(End::Closed { .. })));
}

#[tokio::test(start_paused = true)]
async fn what_a_page_says() {
    let Desk { kim, lee, .. } = desk().await;
    let again = r#"{"settle": {"step": "pay", "decision": "did_not_happen"}}"#;
    act(&kim, "r-1", again, "the bank knows nothing")
        .await
        .unwrap();
    let text = show(&kim, "r-1").await.unwrap();
    let (before, after) = text.split_once(" (ask about the key ").unwrap();
    let (_, after) = after.split_once(")\n").unwrap();
    let expected = "r-1 is held
  pay: unknown
  tell: not_started
so far
  started, by ranvier:system
  began, once, pay
  unknown, pay, the bank did not answer
  proposed, settle did_not_happen, pay, the bank knows nothing, by kim
possible
  happened pay, then it is ready";
    assert_eq!(before, expected);
    assert!(
        after.contains("did_not_happen pay, then it is failed"),
        "{after}"
    );
    assert!(after.contains("kim proposes"), "{after}");
    act(&lee, "r-1", r#""reject""#, "ask again").await.unwrap();
    assert!(act(&lee, "r-1", APPROVE, "").await.is_err());
}

#[tokio::test]
async fn a_configuration_that_is_not_for_production() {
    let client = Client::new(MemoryStore::new());
    let mut config = config(
        r#", "accepted": [{"id": "silent-trouble", "owner": "kim", "reason": "soon", "until": "2020-01-31"}]"#,
    );
    config.bank = "https://test.bank.example".into();
    let report = parts(&client, &config, operators()).unwrap_err();
    let blocks = report.findings.iter();
    let blocks: Vec<_> = blocks.map(|it| (it.id, it.blocks.unwrap())).collect();
    let expected = [
        ("memory-store", "this cannot be accepted"),
        ("silent-trouble", "it was accepted until a day that is over"),
        ("test-bank", "this cannot be accepted"),
    ];
    assert_eq!(blocks, expected);
    // The one it comes with is for a real store.
    assert!(Config::read("service.json").unwrap().review_is_fine());
}

impl Config {
    fn review_is_fine(&self) -> bool {
        use ranvier::startup::Reviewed;
        self.review().is_empty() && self.accepted.len() == 1
    }
}
