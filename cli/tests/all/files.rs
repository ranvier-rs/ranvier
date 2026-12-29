//! `ranvier new` and `ranvier schematic`: they need no server.

use super::*;
use std::fs;
use std::path::PathBuf;

/// A directory of its own, which is gone after the test.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let own = format!("ranvier-cli-{name}-{}", std::process::id());
        let path = std::env::temp_dir().join(own);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, value: &Value) {
        fs::write(self.0.join(name), value.to_string()).unwrap();
    }

    fn ranvier(&self, arguments: &str) -> Ran {
        let mut command = program();
        command
            .args(arguments.split_whitespace())
            .current_dir(&self.0);
        run(command)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        _ = fs::remove_dir_all(&self.0);
    }
}

fn definition(workflow: &str, version: &str, nodes: &Value) -> Value {
    let fingerprint = format!("{nodes}");
    json!({"workflow": workflow, "version": version, "fingerprint": fingerprint,
        "plan": {"name": workflow, "nodes": nodes}})
}

#[test]
fn cli_010_what_has_changed() {
    let place = Place::new("diff");
    let mail = json!({"step": {"name": "mail"}});
    let old = json!([
        {"step": {"name": "reserve", "undo": "once"}},
        {"all": {"name": "send", "lanes": [
            {"plan": {"name": "pack", "nodes": [{"step": {"name": "box", "kind": "tx"}}]}},
            {"plan": {"name": "tell", "nodes": [mail]}, "optional": true},
        ]}},
        {"each": {"name": "lines", "lane": {"plan": {"name": "line", "nodes": [mail]}}}},
        {"choose": {"name": "way", "arms": [{"name": "air", "nodes": [mail]}]}},
    ]);
    let mut new = old.clone();
    new[0]["step"]["undo"] = "repeatable".into();
    new[1]["all"]["lanes"][0]["plan"]["nodes"][0]["step"] =
        json!({"name": "box", "instead": {"name": "bag", "kind": "tx"}, "hold_on_refusal": true});
    new.as_array_mut()
        .unwrap()
        .push(json!({"later": {"name": "x", "color": 3}}));
    let same = definition("same", "1", &json!([mail]));
    let ship = definition("ship", "1", &old);
    place.write(
        "old.json",
        &json!([same, ship, definition("fax", "1", &json!([mail]))]),
    );
    let mail_one = definition("mail", "1", &json!([mail]));
    place.write(
        "new.json",
        &json!([same, definition("ship", "2", &new), mail_one]),
    );

    let shown = place.ranvier("schematic show old.json").out;
    let ship = "\
ship 1
    reserve         undo once
    send            all of
    send/pack
    send/pack/box   tx
    send/tell       optional
    send/tell/mail
    lines           for each
    lines/*
    lines/*/mail
    way             one of
    way/air
    way/air/mail
";
    assert!(shown.contains(ship), "{shown}");

    let changed = place.ranvier("schematic diff old.json new.json");
    assert_eq!(changed.code, 1);
    let expected = "\
fax is gone

new: mail 1
    mail

ship 1 -> 2
  - reserve         undo once
  + reserve         undo repeatable
    send            all of
    send/pack
  - send/pack/box   tx
  + send/pack/box   hold on refusal, instead bag (tx)
    send/tell       optional
    send/tell/mail
    lines           for each
    lines/*
    lines/*/mail
    way             one of
    way/air
    way/air/mail
  + x               later, color 3
";
    assert_eq!(changed.out, expected);

    let none = place.ranvier("schematic diff old.json old.json");
    assert_eq!((none.code, none.out.as_str()), (0, ""));
    // Not said, and so nobody has thought of those that have begun.
    place.write("new.json", &json!([definition("ship", "1", &new)]));
    let silent = place.ranvier("schematic diff old.json new.json").out;
    assert!(
        silent.contains("ship has changed and still has the version 1."),
        "{silent}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_010_what_runs_and_what_comes() {
    let service = Service::new(&[]).await;
    let place = Place::new("running");
    let plans = service.ops(KIM, "plans --json");
    place.write("running.json", &plans.json());
    // As the application writes them.
    place.write("new.json", &plans.json()["items"]);
    let same = place.ranvier("schematic diff running.json new.json");
    assert_eq!((same.code, same.out.as_str()), (0, ""));

    // While something is deployed there are two.
    let mut two = plans.json()["items"].clone();
    let next = definition("refund", "2", &json!([{"step": {"name": "pay"}}]));
    two.as_array_mut().unwrap().push(next.clone());
    place.write("two.json", &two);
    place.write("next.json", &json!([next]));
    let expected = "refund 1 -> 2\n  - book  undo once\n    pay\n";
    for files in ["two.json next.json", "running.json two.json"] {
        let changed = place.ranvier(&format!("schematic diff {files}"));
        assert_eq!(
            (changed.code, changed.out.as_str()),
            (1, expected),
            "{files}"
        );
    }

    let mut command = program();
    command
        .args(["schematic", "diff", "-"])
        .arg(place.0.join("new.json"));
    let mut piped = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    piped
        .stdin
        .take()
        .unwrap()
        .write_all(plans.out.as_bytes())
        .unwrap();
    assert_eq!(piped.wait().unwrap().code(), Some(0));

    for wrong in ["none.json new.json", "new.json none.json"] {
        let missing = place.ranvier(&format!("schematic diff {wrong}"));
        assert!(
            missing.code == 2 && missing.err.starts_with("none.json: "),
            "{missing:?}"
        );
    }
    place.write("other.json", &json!({"name": "shop"}));
    let other = place.ranvier("schematic show other.json");
    assert_eq!(
        (other.code, other.err.as_str()),
        (2, "other.json: these are no definitions of workflows\n")
    );
}

/// The gate builds and tests a project of each template.
#[test]
fn cli_011_a_new_project() {
    let place = Place::new("new");
    let new = place.ranvier("new some/my-shop");
    assert_eq!(new.code, 0, "{new:?}");
    assert!(
        new.out.contains("  cd some/my-shop\n  cargo run\n"),
        "{new:?}"
    );
    let read = |path: &str| fs::read_to_string(place.0.join("some/my-shop").join(path)).unwrap();
    let manifest = read("Cargo.toml");
    assert!(
        manifest.starts_with("[package]\nname = \"my-shop\"\n"),
        "{manifest}"
    );
    assert!(
        !manifest.contains("workspace") && !manifest.contains("path"),
        "{manifest}"
    );
    assert!(read("src/main.rs").contains("cargo run -p my-shop\n"));
    assert_eq!(read(".gitignore"), "/target\n");

    let again = place.ranvier("new some/my-shop --template hello");
    assert!(
        again.code == 2 && again.err.contains("is there already"),
        "{again:?}"
    );
    assert!(
        read("src/main.rs").contains("order"),
        "nothing is written over"
    );
    assert_eq!(place.ranvier("new shelf --template hello").code, 0);
    assert!(place.0.join("shelf/openapi.json").exists());

    for wrong in [
        "Shop", "1shop", "my.shop", "test", "tokio", "ranvier", "..", "/",
    ] {
        let refused = place.ranvier(&format!("new {wrong}"));
        assert_eq!(refused.code, 2, "{wrong}: {refused:?}");
        assert!(wrong.len() < 3 || !place.0.join(wrong).exists(), "{wrong}");
    }
    assert_eq!(place.ranvier("new shop --template saas").code, 2);
}
