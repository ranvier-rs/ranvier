use super::service::{refund, runner};
use super::*;
use ranvier::{End, Flow, Flows, MemoryStore, Outcome, Runner};
use std::future::pending;
use std::time::Duration;

/// The two people of these tests, and the bank does not answer.
struct Desk {
    client: Client<MemoryStore>,
    kim: Client<MemoryStore>,
    lee: Client<MemoryStore>,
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
    tokio::spawn(runner(&client, &config).unwrap().run(pending()));
    client.wait(&refund(), "r-1").await.unwrap();
    Desk {
        kim: client.by(Caller::new("kim")),
        lee: client.by(Caller::new("lee")),
        client,
    }
}

const APPROVE: &str = r#""approve""#;

#[tokio::test(start_paused = true)]
async fn a_value_of_the_wrong_type_is_given_again() {
    let Desk { client, kim, lee } = desk().await;
    let pay = |value: &str| {
        format!(r#"{{"settle": {{"step": "pay", "decision": {{"happened": {value}}}}}}}"#)
    };
    // The next step wants a text.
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

/// The workflow is gone from the service, and one execution was forgotten.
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
    let report = runner(&client, &config).unwrap_err();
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
