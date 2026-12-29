//! `ranvier ops`.

use super::*;

const HELLO: &str = r#"{"name": "ranvier-inspector", "version": "0.60.0", "apis": ["v1"],
    "you": {"subject": "kim", "via": null, "agent": false, "tenant": null, "roles": ["operator"]}}"#;

fn at(url: &str, arguments: &str) -> Ran {
    let mut command = program();
    command.env("RANVIER_INSPECTOR_TOKEN", KIM);
    command.args(["ops", "--url", url]);
    command.args(arguments.split_whitespace());
    run(command)
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_001_where_and_who() {
    let service = Service::new(&[]).await;
    let nowhere = ranvier("ops whoami");
    assert!(
        nowhere.code == 2 && nowhere.err.contains("--url"),
        "{nowhere:?}"
    );
    let nobody = ranvier(&format!("ops whoami --url {}", service.url));
    assert_eq!(nobody.code, 2);
    assert!(nobody.err.contains("RANVIER_INSPECTOR_TOKEN"), "{nobody:?}");

    let me = service.ops(KIM, "whoami");
    assert!(
        me.out
            .starts_with("you      kim\nsees     all tenants\nroles    operator\n"),
        "{me:?}"
    );
    let red = service.ops(RED, "whoami");
    assert!(
        red.out
            .starts_with("you      red\nsees     the tenant red\nroles    none\n"),
        "{red:?}"
    );
    let bot = service.ops(BOT, "whoami --json").json();
    assert_eq!(
        (&bot["you"]["subject"], &bot["you"]["agent"]),
        (&json!("bot"), &json!(true))
    );

    // From a file, with the end of a line. It wins.
    let file = std::env::temp_dir().join(format!("ranvier-token-{}", std::process::id()));
    std::fs::write(&file, format!("{LEE}\n")).unwrap();
    let mut command = service.program(KIM);
    command.arg("whoami").arg("--token-file").arg(&file);
    assert!(run(command).out.starts_with("you      lee\n"));
    std::fs::remove_file(&file).unwrap();
    let mut command = service.program(KIM);
    command.arg("whoami").arg("--token-file").arg(&file);
    let gone = run(command);
    assert!(
        gone.code == 2 && gone.err.contains("ranvier-token-"),
        "{gone:?}"
    );
    let wrong = service.ops("who\nis this", "whoami");
    assert!(
        wrong.code == 2 && !wrong.err.contains("is this"),
        "{wrong:?}"
    );

    // The help does not show a token that is there.
    let help = service.ops(KIM, "--help");
    assert!(help.code == 0 && !help.out.contains(KIM), "{help:?}");
}

#[test]
fn cli_001_the_token_goes_to_that_server_only() {
    for (url, why) in [
        ("http://ops.example.com", "--unencrypted"),
        ("http://127.0.0.1.example.com", "--unencrypted"),
        ("ftp://127.0.0.1", "http://"),
        ("http://kim:hunter2@127.0.0.1", "without a password"),
        ("http://127.0.0.1/?token=hunter2", "without a password"),
        ("127.0.0.1:9090", "address"),
    ] {
        let refused = at(url, "whoami");
        assert_eq!(refused.code, 2, "{url}: {refused:?}");
        assert!(refused.err.contains(why), "{url}: {refused:?}");
        assert!(!refused.err.contains("hunter2"), "{refused:?}");
    }
    // These may be asked, and nobody is there.
    for (url, more) in [
        ("http://localhost:1", ""),
        ("http://[::1]:1", ""),
        ("https://127.0.0.1:1", ""),
        ("http://ranvier.invalid", "--unencrypted"),
    ] {
        let nobody = at(url, &format!("whoami {more}"));
        assert!(
            nobody.code == 3 && nobody.err.contains("cannot be reached"),
            "{url}: {nobody:?}"
        );
    }

    let moved = "HTTP/1.1 307 Moved\r\nlocation: https://evil.example\r\ncontent-length: 0\r\n\r\n";
    let (url, asked) = other(&[moved]);
    let ran = at(&url, "whoami");
    assert!(
        ran.code == 3 && ran.err.contains("https://evil.example"),
        "{ran:?}"
    );
    let asked = asked.join().unwrap().remove(0);
    assert!(asked.starts_with("GET / HTTP/1.1\r\n"), "{asked}");
    assert!(
        asked.contains(&format!("authorization: Bearer {KIM}\r\n")),
        "{asked}"
    );
}

#[test]
fn cli_002_a_server_it_does_not_know() {
    let newer = HELLO.replace("v1", "v2").replace("0.60.0", "0.99.0");
    let (url, asked) = other(&[&answer("200 OK", &newer)]);
    let ran = at(&url, "cancel r-1");
    assert_eq!(ran.code, 3);
    for part in ["v1", "has v2", "0.99.0"] {
        assert!(ran.err.contains(part), "{ran:?}");
    }
    // It was not told to do anything.
    assert_eq!(asked.join().unwrap().len(), 1);

    for (status, body, why) in [
        ("200 OK", "<html>", "no Inspector"),
        ("200 OK", r#"{"name": "shop"}"#, "no Inspector"),
        (
            "404 Not Found",
            r#"{"title": "there is no such page"}"#,
            "no Inspector",
        ),
        ("502 Bad Gateway", "<html>", "502"),
        ("503 Unavailable", r#"{"title": "later"}"#, "later"),
    ] {
        let (url, _) = other(&[&answer(status, body)]);
        let ran = at(&url, "list");
        assert!(
            ran.code == 3 && ran.err.contains(why),
            "{status} {body}: {ran:?}"
        );
    }

    // All that is wrong, and where.
    let wrong =
        r#"{"title": "wrong", "errors": [{"pointer": "/a", "detail": "one"}, {"detail": "two"}]}"#;
    let (url, _) = other(&[&answer("200 OK", HELLO), &answer("422 No", wrong)]);
    let ran = at(&url, "list");
    assert_eq!(
        (ran.code, ran.err.as_str()),
        (1, "wrong\n  /a: one\n  two\n")
    );

    // More than one, and more than this program knows.
    let both = HELLO.replace(r#"["v1"]"#, r#"["v1", "v2"], "mood": "good""#);
    let list = r#"{"items": [], "next": null, "total": 0}"#;
    let (url, asked) = other(&[&answer("200 OK", &both), &answer("200 OK", list)]);
    let ran = at(&format!("{url}/inspector/"), "list --state held --limit 7");
    assert_eq!((ran.code, ran.out.as_str()), (0, "nothing\n"));
    let asked = asked.join().unwrap();
    assert!(asked[0].starts_with("GET /inspector/ "), "{asked:?}");
    let list = "GET /inspector/v1/executions?state=held&limit=7 ";
    assert!(asked[1].starts_with(list), "{asked:?}");

    // Was it done?
    let (url, _) = other(&[
        &answer("200 OK", HELLO),
        "HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\n",
    ]);
    let ran = at(&url, "cancel r-1");
    assert!(
        ran.code == 3 && ran.err.contains("look before you do it again"),
        "{ran:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_003_two_people_decide() {
    let service = Service::new(&["r-1", "r-2", "r-3"]).await;
    let revision = service.revision("r-1").await;

    // Everything has to be said.
    for missing in [
        "close r-1 --reason x",
        "close r-1 --revision 3",
        "happened r-1 --revision 3 --reason x",
    ] {
        assert_eq!(service.ops(KIM, missing).code, 2, "{missing}");
    }
    let text = service.ops(KIM, "happened r-1 pay --revision 3 --reason x --value paid");
    assert!(
        text.code == 2 && text.err.contains("a text needs its own quotes"),
        "{text:?}"
    );

    // As `show` has it, with nothing filled in.
    let empty = service.ops(KIM, "run-again r-1 pay --revision 4 --reason=");
    assert!(empty.code == 1 && empty.err.contains("reason"), "{empty:?}");
    let stale = service.ops(KIM, "run-again r-1 pay --revision 1 --reason x");
    assert_eq!(stale.code, 1);
    assert!(stale.err.contains(&format!("now {revision}")), "{stale:?}");
    let nobody = service.ops(RED, &format!("close r-1 --revision {revision} --reason x"));
    assert_eq!(nobody.code, 1, "{nobody:?}");

    let paid = format!("happened r-1 pay --revision {revision} --reason seen --value \"p-7\"");
    let paid = service.ops(KIM, &paid);
    assert_eq!(paid.code, 0, "{paid:?}");
    assert!(paid.out.starts_with("Nothing has happened yet"), "{paid:?}");
    // One that may not decide is not told what it is.
    let seen = service.ops(LEE, "show r-1").out;
    let value = "kim has proposed: happened pay, with the value \"p-7\"\n  seen\n";
    assert!(seen.contains(value), "{seen}");
    let seen = service.ops(EYE, "show r-1").out;
    let value = "kim has proposed: happened pay, with a value that only an operator sees\n";
    assert!(seen.contains(value) && !seen.contains("p-7"), "{seen}");

    let approve = paid.out.lines().last().unwrap().trim();
    let approve = approve.strip_prefix("ranvier ops ").unwrap();
    assert_eq!(service.ops(KIM, approve).code, 1, "not oneself");
    let paid = service.ops(LEE, approve);
    assert!(
        paid.out
            .starts_with("It is done. r-1 has now the revision "),
        "{paid:?}"
    );
    let ended = service.client.wait(&refund(), "r-1").await.unwrap();
    assert!(format!("{ended:?}").contains("p-7"), "{ended:?}");

    let revision = service.revision("r-2").await;
    let close = service.ops(
        KIM,
        &format!("close r-2 --revision {revision} --reason lost"),
    );
    assert!(
        close.out.starts_with("Nothing has happened yet"),
        "{close:?}"
    );
    let shown = service.ops(LEE, "show r-2");
    for part in [
        "kim has proposed: close\n  lost\n",
        "  ranvier ops reject r-2 --revision ",
    ] {
        assert!(shown.out.contains(part), "{shown:?}");
    }
    let next = revision + 1;
    let rejected = service.ops(LEE, &format!("reject r-2 --revision {next}"));
    assert_eq!(rejected.code, 0, "{rejected:?}");

    let revision = service.revision("r-3").await;
    let no = service.ops(
        KIM,
        &format!("did-not-happen r-3 pay --revision {revision} --reason asked --json"),
    );
    assert_eq!(no.json()["outcome"], "proposed");
    let approve = format!("approve r-3 --revision {} --json", no.json()["revision"]);
    assert_eq!(service.ops(LEE, &approve).json()["outcome"], "applied");
    let ended = service.client.wait(&refund(), "r-3").await.unwrap();
    assert!(format!("{ended:?}").contains("Failed"), "{ended:?}");
    let revision = service.revision("r-3").await;
    let again = service.ops(
        KIM,
        &format!("restart r-3 r-4 --revision {revision} --reason again"),
    );
    assert_eq!(again.code, 0, "{again:?}");
    service.client.wait(&refund(), "r-4").await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_003_requests_schedules_and_the_store() {
    let service = Service::new(&["r-1"]).await;
    for request in ["pause", "resume", "cancel"] {
        let done = service.ops(KIM, &format!("{request} r-1"));
        assert!(
            done.code == 0 && done.out.contains("ranvier ops show r-1"),
            "{done:?}"
        );
    }
    assert_eq!(service.ops(RED, "cancel r-1").code, 1);

    let mode = service.ops(KIM, "mode draining --reason move");
    assert_eq!(
        (mode.code, mode.out.as_str()),
        (0, "The store is draining\n")
    );
    let store = service.ops(KIM, "store").out;
    assert!(
        store.starts_with("The store is draining: it takes no new executions\n  since "),
        "{store}"
    );
    assert!(store.contains("by kim: move\n"), "{store}");
    assert!(
        store.contains("There are executions that have not ended"),
        "{store}"
    );
    assert_eq!(service.ops(KIM, "mode shut --reason move").code, 2);
    assert_eq!(service.ops(KIM, "mode open --reason back").code, 0);

    let hold = service.ops(KIM, "hold-schedule nightly --reason later");
    assert_eq!(hold.out, "nightly is held\n");
    let held = service.ops(KIM, "schedules").out;
    assert!(
        held.contains("held by kim: later") && held.contains("0 3 * * * UTC"),
        "{held}"
    );
    assert_eq!(service.ops(KIM, "release-schedule nightly").code, 0);
    let there = service.ops(KIM, "delete-schedule nightly");
    assert_eq!(there.code, 1, "a runner has it: {there:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_004_what_it_ends_with() {
    let service = Service::new(&["r-1"]).await;
    assert_eq!(service.ops(KIM, "list").code, 0);
    let fit = service.ops(KIM, "check");
    assert_eq!((fit.code, fit.out.as_str()), (0, "1 can go on, 0 cannot\n"));
    let missing = service.ops(KIM, "show r-9");
    assert_eq!((missing.code, missing.out.as_str()), (1, ""));
    assert_eq!(missing.err, "there is none, or not for you\n");
    let unknown = service.ops("a-token-that-nobody-has-and-is-long", "list");
    assert!(
        unknown.code == 1 && unknown.err.contains("does not know this token"),
        "{unknown:?}"
    );
    // Something is wrong with the log, also if a program asks.
    let broken = service.ops(KIM, "audit-check");
    assert_eq!(broken.code, 1);
    assert!(
        broken.out.starts_with("3 entries are") && broken.out.contains("NOT AS IT WAS: seal 1\n"),
        "{broken:?}"
    );
    let broken = service.ops(KIM, "audit-check --json");
    assert!(
        broken.code == 1 && broken.out.starts_with('{'),
        "{broken:?}"
    );
    assert_eq!(service.ops(KIM, "nothing").code, 2);
    assert!(ranvier("--version").out.starts_with("ranvier 0."));

    // One that has a workflow nobody has.
    async fn wait(_: Cx<()>, _: u32) -> Result<u32, Failure> {
        Ok(1)
    }
    let gone = Flow::new("gone").step("wait", wait).build();
    service.client.start(&gone, "g-1", &1).await.unwrap();
    let unfit = service.ops(KIM, "check");
    assert_eq!(unfit.code, 1);
    assert!(
        unfit.out.contains("g-1  gone") && unfit.out.ends_with("1 can go on, 1 cannot\n"),
        "{unfit:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_005_what_people_and_programs_read() {
    let service = Service::new(&["r-1"]).await;
    // As the server gave it.
    let shown = service.ops(KIM, "show r-1 --json").json();
    let reason = shown["execution"]["reason"].as_str().unwrap();
    assert!(reason.contains("\u{1b}[2J"), "{reason:?}");
    let missing = service.ops(KIM, "show r-9 --json");
    assert_eq!(missing.out, "");
    let missing: Value = serde_json::from_str(&missing.err).unwrap();
    assert_eq!(missing["status"], 404);
    let nowhere: Value = serde_json::from_str(&ranvier("ops list --json").err).unwrap();
    assert!(nowhere["title"].is_string());
    let nothing = service.ops(KIM, "cancel r-1 --json");
    assert_eq!((nothing.code, nothing.out.as_str()), (0, ""));

    // Nothing that a step says moves the cursor.
    for arguments in ["show r-1", "list", "history r-1"] {
        let shown = service.ops(KIM, arguments).out;
        assert!(!shown.contains('\u{1b}'), "{shown:?}");
        assert!(
            shown.contains(r"no answer\u{1b}[2J from the bank"),
            "{shown}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_006_what_can_be_done_can_be_pasted() {
    let odd = "it's?a#b%2e&c";
    let service = Service::new(&["r-1", odd, "-r"]).await;
    let revision = service.revision("r-1").await;
    let shown = service.ops(KIM, "show r-1").out;
    let begin = "r-1: refund is held at pay\n  ";
    assert!(shown.starts_with(begin), "{shown}");
    for part in [
        "STEP  STATE      REASON\nbook  completed\npay   unknown    no answer",
        &format!("  ranvier ops happened r-1 pay --revision {revision} --reason '' --value ''\n"),
        &format!("  ranvier ops did-not-happen r-1 pay --revision {revision} --reason ''\n"),
        "      ask with the key ",
        "      then it is failed at pay, undoes book\n",
        "      another person has to approve it\n",
        " by ranvier:system, changed ",
    ] {
        assert!(shown.contains(part), "{part}\n\n{shown}");
    }
    // At the top and at the step, and not once more for everything that can be done.
    assert_eq!(shown.matches("no answer").count(), 2, "{shown}");

    let mut command = service.program(KIM);
    let quoted = run({
        command.args(["show", odd]);
        command
    });
    let close = r"  ranvier ops close 'it'\''s?a#b%2e&c' --revision ";
    assert!(quoted.code == 0 && quoted.out.contains(close), "{quoted:?}");
    let dashed = service.ops(KIM, "show -- -r").out;
    let line = dashed
        .lines()
        .find(|line| line.contains("run-again"))
        .unwrap();
    let line = line.trim().strip_prefix("ranvier ops ").unwrap();
    let line = line.replace("''", "asked");
    assert!(line.ends_with(" -- -r pay"), "{line}");
    let again = service.ops(KIM, &line);
    assert_eq!(again.code, 0, "{again:?}");
    // It would be another address.
    let up = service.ops(KIM, "show ..");
    assert!(up.code == 2 && up.err.contains("over HTTP"), "{up:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_007_lists() {
    let service = Service::new(&["r-1", "r-2", "r-3"]).await;
    let first = service.ops(KIM, "list --limit 2").out;
    let lines: Vec<_> = first.lines().collect();
    assert!(
        lines[0].starts_with("ID   WORKFLOW  STATE  STEP  CHANGED "),
        "{first}"
    );
    assert!(
        lines[2].starts_with("r-2  refund    held   pay   20"),
        "{first}"
    );
    let more = lines[3].strip_prefix("There is more: ").unwrap();
    let second = service.ops(KIM, &format!("list --limit 2 {more}")).out;
    assert!(
        second.contains("r-3") && !second.contains("There is more"),
        "{second}"
    );

    for (arguments, count) in [
        ("--workflow refund --state held --unfinished", 3),
        ("--workflow other", 0),
        ("--state completed", 0),
        ("--tenant red", 0),
        ("--parent r-1", 0),
        ("--unchanged-for 2h", 0),
        ("--unchanged-for 0s", 3),
    ] {
        let found = service.ops(KIM, &format!("list --json {arguments}")).json();
        assert_eq!(
            found["items"].as_array().unwrap().len(),
            count,
            "{arguments}"
        );
    }
    for wrong in [
        "--unchanged-for 2w",
        "--unchanged-for h",
        "--unchanged-for 99999999999999999999d",
        "--unchanged-for 9999999999999999999d",
    ] {
        assert_eq!(
            service.ops(KIM, &format!("list {wrong}")).code,
            2,
            "{wrong}"
        );
    }
    let wrong = service.ops(KIM, "list --state asleep");
    assert!(wrong.code == 1 && wrong.err.contains("state"), "{wrong:?}");

    let history = service.ops(KIM, "history r-1").out;
    assert!(history.contains(" pay #1 "), "{history}");
    let definition = service.ops(KIM, "definition r-1").out;
    assert_eq!(definition, "refund 1\n    book  undo once\n    pay\n");
    assert_eq!(service.ops(KIM, "plans").out, definition);
    let runners = service.ops(KIM, "runners").out;
    assert!(runners.contains("  refund 1 "), "{runners}");
    let audit = service
        .ops(KIM, "audit --target executions/r-1 --what x --subject kim")
        .out;
    assert!(
        audit.contains("  kim  inspector.cancel  executions/r-1  done"),
        "{audit}"
    );
}
