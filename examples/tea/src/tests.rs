use super::*;
use ranvier::testing::{Crashes, check_shelf, to_the_end};
use ranvier::{Decision, Filter};
use std::path::PathBuf;

/// One of its own for each test, gone at the end.
struct Place(PathBuf);

impl Place {
    fn new() -> Self {
        let name = format!("tea-{}.db", uuid::Uuid::new_v4());
        Self(std::env::temp_dir().join(name))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        for more in ["", "-wal", "-shm"] {
            let mut path = self.0.clone().into_os_string();
            path.push(more);
            _ = std::fs::remove_file(path);
        }
    }
}

/// Other tests may keep the disk busy.
async fn patient(path: &Path) -> ShelfStore<File> {
    store(path).await.unwrap().timeout(MINUTE)
}

#[tokio::test(flavor = "multi_thread")]
async fn it_can_keep_journals() {
    let place = Place::new();
    check_shelf(&File::open(&place.0).await.unwrap()).await;
}

/// Whenever the program dies, the tea is served once.
#[tokio::test]
async fn it_goes_on() {
    for mut crash in Crashes::new() {
        let place = Place::new();
        let client = Client::new(patient(&place.0).await);
        let runner = |client: &Client<_>| Runner::new(client, (), Flows::new().with(tea()));
        let end = crash.run(&client, runner, async {
            let sencha = "sencha".to_owned();
            client.start(&tea(), "one", &sencha).await.unwrap();
            // Nobody waits three minutes, and to pour again is fine.
            to_the_end(&client, &tea(), "one", |_| Decision::RunAgain).await
        });
        let ready = "The sencha is ready.".to_owned();
        assert_eq!(end.await.unwrap(), End::Completed(ready), "{crash}");

        // Another process finds it.
        let other = Client::new(patient(&place.0).await);
        let list = other.list(&Filter::default()).await.unwrap();
        assert_eq!(list.executions[0].id, "one");
        assert_eq!(list.executions[0].state.to_string(), "completed");
    }
}

/// Several programs with the same file share the work.
#[tokio::test(flavor = "multi_thread")]
async fn two_at_the_same_time() {
    let place = Place::new();
    let at_once = Flow::<(), String, _, _, _>::new("at-once")
        .step("serve", serve)
        .build();
    let mut stops = Vec::new();
    let mut runs = Vec::new();
    for _ in 0..2 {
        let client = Client::new(patient(&place.0).await);
        let (stop, stopped) = oneshot::channel::<()>();
        let runner = Runner::new(&client, (), Flows::new().with(at_once.clone()));
        runs.push(tokio::spawn(runner.run(async { _ = stopped.await })));
        stops.push(stop);
    }
    let client = Client::new(patient(&place.0).await);
    for number in 0..20 {
        let id = format!("cup-{number}");
        client.start(&at_once, &id, &id).await.unwrap();
    }
    for number in 0..20 {
        let ended = client.wait(&at_once, &format!("cup-{number}")).await;
        let ready = format!("The cup-{number} is ready.");
        assert_eq!(ended.unwrap(), Outcome::Ended(End::Completed(ready)));
    }
    drop(stops);
    for run in runs {
        run.await.unwrap().unwrap();
    }
}
