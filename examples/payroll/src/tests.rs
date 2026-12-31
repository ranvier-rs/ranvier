use super::*;
use ranvier::{ActError, End, Mode, Outcome, StartError, Started, StoreError};

fn raise() -> Change {
    Change {
        employee: "lee".into(),
        salary: 4200,
    }
}

fn hr(name: &str, company: &str) -> Caller {
    person(name, company, &["hr".into(), "admin".into()]).unwrap()
}

fn old() -> Keyring {
    Keyring::new("2026", [1; 32])
}

struct Running {
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<std::result::Result<(), StoreError>>,
}

impl Running {
    async fn ends(self) {
        drop(self.stop);
        self.task.await.unwrap().unwrap();
    }
}

fn run(client: &Client<MemoryStore>, payroll: &Payroll) -> Running {
    let (stop, stopped) = oneshot::channel();
    let flows = Flows::new().with(change_salary());
    let runner = Runner::new(client, payroll.clone(), flows);
    let task = tokio::spawn(runner.run(async { _ = stopped.await }));
    Running { stop, task }
}

#[tokio::test]
async fn who_may_change_a_salary() {
    let client = Client::new(store(old()));
    let start = async |caller: Caller| {
        let client = client.by(caller);
        client.start(&change_salary(), "lee-1", &raise()).await
    };
    let forbidden = Err(StartError::Forbidden);
    assert_eq!(start(person("kim", "red", &[]).unwrap()).await, forbidden);
    assert_eq!(start(hr("lee", "red")).await, forbidden, "their own");
    let required = StoreError::TenantRequired;
    let nobody = start(Caller::new("kim")).await;
    assert_eq!(nobody, Err(StartError::Store(required)));
    assert!(person("kim", "green", &[]).is_err());
    assert_eq!(start(hr("kim", "red")).await, Ok(Started::New));
    // Not even that it is there.
    let other = client.by(hr("kim", "blue")).explain("lee-1").await;
    assert_eq!(other.err(), Some(StoreError::NotFound));
}

#[tokio::test]
async fn what_the_month_refuses_is_done_again() {
    let client = Client::new(store(old()));
    let payroll = Payroll::default();
    payroll.month().is_closed = true;
    let running = run(&client, &payroll);
    let kim = client.by(hr("kim", "red"));
    let workflow = change_salary();
    kim.start(&workflow, "lee-1", &raise()).await.unwrap();
    let end = kim.wait(&workflow, "lee-1").await.unwrap();
    assert!(matches!(end, Outcome::Ended(End::Failed { .. })), "{end:?}");
    payroll.month().is_closed = false;
    // Requesting it twice makes one change.
    for _ in 0..2 {
        kim.restart(&workflow, "lee-1", "lee-2").await.unwrap();
    }
    let end = kim.wait(&workflow, "lee-2").await;
    assert_eq!(end, Ok(Outcome::Ended(End::Completed(None))));
    assert_eq!(payroll.month().salaries["lee"], 4200);
    assert_eq!(clean_up(&client).await.unwrap(), 0);
    running.ends().await;
}

/// A new key every year, and no key that is older than the data that is kept.
#[tokio::test]
async fn a_new_key_and_one_that_is_forgotten() {
    let workflow = change_salary();
    let kept = MemoryStore::new();
    let kim = |keys: Keyring| {
        let store = kept.clone().codec(keys);
        Client::new(store).by(hr("kim", "red"))
    };
    let first = kim(old());
    first.start(&workflow, "lee-1", &raise()).await.unwrap();

    let new = || Keyring::new("2027", [2; 32]);
    let both = kim(new().with("2026", [1; 32]));
    both.start(&workflow, "lee-2", &raise()).await.unwrap();
    for id in ["lee-1", "lee-2"] {
        assert_eq!(both.explain(id).await.unwrap().unread, None);
    }

    let last = kim(new());
    let unread = last.explain("lee-1").await.unwrap().unread;
    assert_eq!(unread.unwrap(), r#"there is no key "2026" any more"#);
    assert_eq!(last.explain("lee-2").await.unwrap().unread, None);
}

/// Run this once, when every process has the keys.
#[tokio::test]
async fn nobody_starts_without_a_key_any_more() {
    let kept = MemoryStore::new();
    let operator = Client::new(kept.clone().codec(old())).by(Caller::new("lee"));
    operator.require_encryption().await.unwrap();
    let forgot = Client::new(kept).by(hr("kim", "red"));
    let started = forgot.start(&change_salary(), "lee-1", &raise()).await;
    assert_eq!(started, Err(StartError::CodecRequired));
    // This cannot be undone.
    assert_eq!(
        operator.set_mode(Mode::Open, "why").await,
        Ok::<(), ActError>(())
    );
    assert!(operator.mode().await.unwrap().requires_encryption);
}
