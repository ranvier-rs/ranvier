//! Journals that a version has written, in `formats/`. As long as the format of the
//! store is the same, every later version reads them, and does next what the one that
//! wrote them would have done: that a text can still be read is not enough.
//!
//! The file of a version is written once, with its code, and never again:
//! `RANVIER_WRITE_FORMAT=0.61.0 cargo test -p ranvier --lib of_versions_before`.

use super::stores;
use crate::client::{Client, End, Outcome};
use crate::flow::Workflow;
use crate::look::Filter;
use crate::machine::explore::written;
use crate::machine::view::Phase;
use crate::runner::{Flows, Runner};
use crate::step::{Cx, Failure};
use crate::store::{MemoryShelf, ShelfStore};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;
use tokio::sync::oneshot;

#[test]
fn jrn_008_the_journals_of_versions_before() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("formats");
    if let Ok(version) = std::env::var("RANVIER_WRITE_FORMAT") {
        keep(
            &directory.join(format!("{version}.jsonl")),
            &written::write(),
        );
    }
    let mut read = 0;
    for (file, text) in kept(&directory) {
        if !file.starts_with(SHELF) {
            read += written::read(&text, &file);
        }
    }
    assert!(read > 1000, "only {read} moves");
}

/// The files with all that is in a shelf begin with this.
const SHELF: &str = "shelf-";

fn keep(file: &Path, text: &str) {
    assert!(!file.exists(), "what a version has written does not change");
    std::fs::write(file, text).unwrap();
}

fn kept(directory: &Path) -> Vec<(String, String)> {
    let files = std::fs::read_dir(directory).unwrap().map(|file| {
        let file = file.unwrap();
        let text = std::fs::read_to_string(file.path()).unwrap();
        (file.file_name().into_string().unwrap(), text)
    });
    files.collect()
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

type Tea = Workflow<(), String, String>;

/// Not to be changed: there are executions of these.
fn flows() -> (Tea, Tea) {
    async fn more(_: Cx<()>, tea: String) -> Result<String, Failure> {
        match tea.as_str() {
            "salt" => Err(Failure::unknown("nobody knows what this is")),
            _ => Ok(tea + "!"),
        }
    }
    let part = crate::flow::Flow::new("part").step("a", more).build();
    let tea = crate::flow::Flow::new("tea")
        .step("a", more)
        .child("part", &part)
        .sleep("rest", DAY)
        .step("b", more)
        .build();
    (tea, part)
}

/// It goes on until what it gives is dropped.
fn runs(client: &Client<ShelfStore<MemoryShelf>>) -> oneshot::Sender<()> {
    let (tea, part) = flows();
    let runner = Runner::new(client, (), Flows::new().with(tea).with(part));
    let (stop, stopped) = oneshot::channel::<()>();
    tokio::spawn(runner.run(async { _ = stopped.await }));
    stop
}

/// Executions in several states, and all else that there is in a shelf.
async fn a_shelf() -> MemoryShelf {
    let shelf = MemoryShelf::default();
    let store = ShelfStore::on(shelf.clone()).ahead(0);
    let client = Client::new(store.clone());
    let (tea, _) = flows();
    let runs = runs(&client);
    client
        .start(&tea, "done", &"mint".to_owned())
        .await
        .unwrap();
    while client.explain("done").await.unwrap().summary.state != Phase::Waiting {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    store.skip(DAY);
    client.wait(&tea, "done").await.unwrap();
    client
        .start(&tea, "rests", &"sencha".to_owned())
        .await
        .unwrap();
    client
        .start(&tea, "asks", &"salt".to_owned())
        .await
        .unwrap();
    client.wait(&tea, "asks").await.unwrap();
    while client.explain("rests").await.unwrap().summary.state != Phase::Waiting {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    stores::one_schedule(&store).await;
    client
        .set_mode(crate::mode::Mode::Open, "we are there")
        .await
        .unwrap();
    // It dies here and does not leave.
    std::mem::forget(runs);
    shelf
}

async fn goes_on(texts: BTreeMap<String, String>) {
    let kinds: std::collections::BTreeSet<_> = texts
        .keys()
        .filter_map(|name| name.split('/').next())
        .collect();
    for kind in [
        "child",
        "due",
        "execution",
        "format",
        "offers",
        "open",
        "plan",
        "record",
        "runner",
        "schedule",
        "setting",
        "trouble",
    ] {
        assert!(kinds.contains(kind), "{kind}: {kinds:?}");
    }
    let store = ShelfStore::on(MemoryShelf::with(texts)).ahead(2 * DAY.as_millis() as i64);
    let client = Client::new(store.clone());
    let (tea, _) = flows();
    assert_eq!(
        client.mode().await.unwrap().reason.as_deref(),
        Some("we are there")
    );
    assert!(!client.schedules().await.unwrap().is_empty());
    let all = client.list(&Filter::default()).await.unwrap();
    assert!(all.executions.len() >= 5, "{all:?}");
    let runs = runs(&client);
    for (id, wanted) in [("done", "mint!!!"), ("rests", "sencha!!!")] {
        let end = client.wait(&tea, id).await.unwrap();
        assert_eq!(
            end,
            Outcome::Ended(End::Completed(wanted.to_owned())),
            "{id}"
        );
    }
    assert_eq!(
        client.explain("asks").await.unwrap().summary.state,
        Phase::Held
    );
    drop(runs);
    tokio::time::sleep(Duration::from_millis(5)).await;
    assert_eq!(client.purge("tea", Duration::ZERO).await.unwrap(), 4);
}

/// What a version has kept in a shelf, the ones after it go on with.
#[tokio::test(start_paused = true)]
async fn jrn_008_the_shelves_of_versions_before() {
    let shelf = a_shelf().await;
    // Until its last write.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut texts = shelf.texts().await;
    // The file is public, and nobody has to know where it was made.
    for (_, text) in texts
        .iter_mut()
        .filter(|(name, _)| name.starts_with("runner/"))
    {
        let mut runner: serde_json::Value = serde_json::from_str(text).unwrap();
        runner["name"] = "somewhere/1".into();
        *text = runner.to_string();
    }
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("formats");
    if let Ok(version) = std::env::var("RANVIER_WRITE_FORMAT") {
        let lines = texts
            .iter()
            .map(|text| serde_json::to_string(&text).unwrap() + "\n");
        let lines: String = lines.collect();
        keep(&directory.join(format!("{SHELF}{version}.jsonl")), &lines);
    }
    goes_on(texts).await;
    for (file, text) in kept(&directory) {
        if file.starts_with(SHELF) {
            let texts = text.lines().map(|line| serde_json::from_str(line).unwrap());
            goes_on(texts.collect()).await;
        }
    }
}
