mod audit;
mod who;

use crate::*;
use ranvier::startup::{Profile, check};
use ranvier::{
    Caller, Cx, Delegation, Failure, Flow, Flows, MemoryStore, Mode, Runner, Schedule, Workflow,
};
use ranvier_http::http::{Method, Request, StatusCode};
use ranvier_http::{Body, Response, Routes};
use serde_json::{Value, json};
use std::future::pending;
use std::time::Duration;

const KIM: &str = "the-token-of-kim-which-is-long-enough";
const LEE: &str = "the-token-of-lee-which-is-long-enough";
const ANN: &str = "the-token-of-ann-which-is-long-enough";
const RED: &str = "the-token-of-red-which-is-long-enough";
const BOT: &str = "the-token-of-bot-which-is-long-enough";
const WEB: &str = "the-token-of-web-which-is-long-enough";

/// Kim and Lee decide, Ann looks, Red is of the tenant `red`, the bot is a tool, and the
/// web acts for people of `red`.
fn credentials() -> Credentials {
    let all = json!([
        {"token": KIM, "subject": "kim", "all_tenants": true, "roles": ["operator"]},
        {"token": LEE, "subject": "lee", "all_tenants": true, "roles": ["operator"]},
        {"token": ANN, "subject": "ann", "all_tenants": true},
        {"token": RED, "subject": "red", "tenant": "red", "roles": ["operator"]},
        {"token": BOT, "subject": "bot", "all_tenants": true, "roles": ["operator"], "agent": true},
        {"token": WEB, "subject": "web", "all_tenants": true, "roles": ["operator"],
         "acts_for": {"tenants": ["red"], "roles": ["operator"]}},
    ]);
    Credentials::read(&all.to_string()).unwrap()
}

async fn pay(_: Cx<()>, _: u32) -> Result<String, Failure> {
    Err(Failure::unknown("the bank did not answer"))
}

fn refund() -> Workflow<(), u32, String> {
    Flow::new("refund").step("pay", pay).build()
}

fn flows() -> Flows<()> {
    let every_day = Schedule::cron("nightly", "0 3 * * *", "UTC");
    Flows::new()
        .with(refund())
        .schedule(every_day, &refund(), |_| 1)
}

struct Desk {
    client: Client<MemoryStore>,
    endpoint: Endpoint,
}

impl Desk {
    /// `r-1` of the tenant `red` and `r-2` of `blue` wait for a person.
    async fn new() -> Self {
        Self::with(|inspector| inspector).await
    }

    async fn with(set: impl FnOnce(Inspector<MemoryStore>) -> Inspector<MemoryStore>) -> Self {
        // Whoever does not say which tenant they mean gets nothing from it.
        let client = Client::new(MemoryStore::new().tenant_required()).across_tenants();
        for (id, tenant) in [("r-1", "red"), ("r-2", "blue")] {
            let mut caller = Caller::new("shop");
            caller.tenant = Some(tenant.to_owned());
            let shop = client.by(caller);
            shop.start(&refund(), id, &30).await.unwrap();
        }
        let runner = Runner::new(&client, (), flows());
        let inspector = Inspector::new(&client, credentials()).runner(runner.handle());
        tokio::spawn(runner.run(pending()));
        for id in ["r-1", "r-2"] {
            client.wait(&refund(), id).await.unwrap();
        }
        // The runner gives its sign of life, and finds the schedule.
        tokio::time::sleep(Duration::from_secs(1)).await;
        Self {
            client,
            endpoint: set(inspector).into(),
        }
    }

    async fn ask(&self, token: &str, method: Method, path: &str, body: Value) -> (u16, Value) {
        let headers = [("authorization", format!("Bearer {token}"))];
        let answer = ask(&self.endpoint, method, path, &headers, body).await;
        read(answer).await
    }

    async fn get(&self, token: &str, path: &str) -> Value {
        let (status, body) = self.ask(token, Method::GET, path, Value::Null).await;
        assert_eq!(status, 200, "{path}: {body}");
        body
    }

    async fn post(&self, token: &str, path: &str, body: Value) -> (u16, Value) {
        self.ask(token, Method::POST, path, body).await
    }

    /// What somebody decides about the execution as it is.
    async fn act(&self, token: &str, id: &str, action: Value) -> (u16, Value) {
        let now = self.get(KIM, &format!("/v1/executions/{id}")).await;
        let revision = &now["execution"]["revision"];
        let decided = json!({"revision": revision, "action": action, "reason": "I asked"});
        let path = format!("/v1/executions/{id}/actions");
        self.post(token, &path, decided).await
    }
}

async fn ask(
    endpoint: &Endpoint,
    method: Method,
    path: &str,
    headers: &[(&str, String)],
    body: Value,
) -> Response {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, value);
    }
    let body = if body.is_null() {
        Body::empty()
    } else {
        request = request.header("content-type", "application/json");
        body.to_string().into()
    };
    endpoint.ask(request.body(body).unwrap()).await
}

async fn read(mut answer: Response) -> (u16, Value) {
    let body = answer.body_mut().read(1 << 20).await.unwrap();
    let body = serde_json::from_slice(&body).unwrap_or_default();
    (answer.status().as_u16(), body)
}

fn ids(page: &Value) -> Vec<&str> {
    let items = page["items"].as_array().unwrap();
    items.iter().map(|it| it["id"].as_str().unwrap()).collect()
}

#[tokio::test(start_paused = true)]
async fn ins_008_pages_of_executions() {
    let desk = Desk::new().await;
    let first = desk.get(ANN, "/v1/executions?limit=1").await;
    assert_eq!(ids(&first), ["r-1"]);
    let next = first["next"].as_str().unwrap();
    let path = format!("/v1/executions?limit=1&after={next}");
    let second = desk.get(ANN, &path).await;
    assert_eq!(ids(&second), ["r-2"]);
    assert_eq!(second["next"], Value::Null);
    for (query, found) in [
        (
            "state=held&workflow=refund&unfinished=true",
            vec!["r-1", "r-2"],
        ),
        ("tenant=blue", vec!["r-2"]),
        ("workflow=other", vec![]),
        ("state=completed", vec![]),
        ("parent=r-1", vec![]),
        ("unchanged_for=3600", vec![]),
        ("unchanged_for=0", vec!["r-1", "r-2"]),
    ] {
        let page = desk.get(ANN, &format!("/v1/executions?{query}")).await;
        assert_eq!(ids(&page), found, "{query}");
    }
    let (status, _) = desk
        .ask(ANN, Method::GET, "/v1/executions?state=odd", Value::Null)
        .await;
    assert_eq!(status, 400);

    let one = &first["items"][0];
    assert_eq!(one["state"], "held");
    assert_eq!(one["caller"]["subject"], "shop");
    let at = one["started_at"].as_str().unwrap();
    assert!(
        at.starts_with("20") && at.contains('T') && at.ends_with('Z'),
        "{at}"
    );

    let path = "/v1/executions/r-1/history";
    let all = desk.get(ANN, path).await;
    let what: Vec<_> = all["items"].as_array().unwrap().iter().collect();
    let what: Vec<_> = what.iter().map(|it| it["what"].as_str().unwrap()).collect();
    assert_eq!(what, ["started", "began", "unknown"]);
    let whole = desk.get(ANN, &format!("{path}?limit=3")).await;
    assert_eq!(whole, all);
    let part = desk.get(ANN, &format!("{path}?limit=2")).await;
    assert_eq!(part["next"], "2");
    let part = desk.get(ANN, &format!("{path}?limit=2&after=2")).await;
    assert_eq!(part["items"][0]["reason"], "the bank did not answer");
    assert_eq!(part["next"], Value::Null);
    let odd = format!("{path}?after=x");
    let (status, _) = desk.ask(ANN, Method::GET, &odd, Value::Null).await;
    assert_eq!(status, 400);
}

#[tokio::test(start_paused = true)]
async fn ins_009_a_value_that_waits_for_approval() {
    let desk = Desk::new().await;
    let happened = json!({"kind": "happened", "step": "pay", "value": "p-7"});
    let (status, acted) = desk.act(KIM, "r-1", happened.clone()).await;
    assert_eq!((status, &acted["outcome"]), (200, &json!("proposed")));

    let seen = desk.get(LEE, "/v1/executions/r-1").await;
    assert_eq!(seen["proposal"]["action"], happened);
    assert_eq!(seen["proposal"]["hides_value"], false);
    assert_eq!(seen["proposal"]["by"]["subject"], "kim");
    let seen = desk.get(ANN, "/v1/executions/r-1").await;
    let hidden = json!({"kind": "happened", "step": "pay", "value": null});
    assert_eq!(seen["proposal"]["action"], hidden);
    assert_eq!(seen["proposal"]["hides_value"], true);
    let text = desk
        .get(LEE, "/v1/executions/r-1/history")
        .await
        .to_string();
    assert!(!text.contains("p-7"), "{text}");

    // Without a value there is nothing to hide.
    let again = json!({"kind": "run_again", "step": "pay"});
    desk.act(KIM, "r-2", again.clone()).await;
    let seen = desk.get(ANN, "/v1/executions/r-2").await;
    assert_eq!(seen["proposal"]["action"], again);
    assert_eq!(seen["proposal"]["hides_value"], false);
}

#[tokio::test(start_paused = true)]
async fn ins_010_two_people_decide() {
    let desk = Desk::new().await;
    let seen = desk.get(KIM, "/v1/executions/r-1").await;
    let offers = seen["offers"].as_array().unwrap();
    let offered: Vec<_> = offers.iter().map(|it| &it["action"]).collect();
    assert_eq!(
        offered,
        ["happened", "did_not_happen", "run_again", "close"]
    );
    assert_eq!(offers[0]["leads_to"]["state"], "completed");
    assert_eq!(offers[0]["needs_approval"], true);
    assert_eq!(seen["steps"][0]["state"], "unknown");

    let happened = json!({"kind": "happened", "step": "pay", "value": "p-7"});
    let (_, proposed) = desk.act(KIM, "r-1", happened.clone()).await;
    let path = "/v1/executions/r-1/actions";
    let old = &seen["execution"]["revision"];
    let (status, stale) = desk
        .post(
            LEE,
            path,
            json!({"revision": old, "action": {"kind": "approve"}}),
        )
        .await;
    assert_eq!((status, &stale["type"]), (409, &json!("/problems/stale")));
    assert_eq!(stale["revision"], proposed["revision"]);

    let approve = json!({"kind": "approve"});
    let (status, _) = desk.act(KIM, "r-1", approve.clone()).await;
    assert_eq!(status, 403, "it is their own");
    let (status, acted) = desk.act(LEE, "r-1", approve.clone()).await;
    assert_eq!((status, &acted["outcome"]), (200, &json!("applied")));
    let end = desk.client.wait(&refund(), "r-1").await.unwrap();
    assert!(format!("{end:?}").contains("p-7"), "{end:?}");
    let (status, ended) = desk.act(LEE, "r-1", approve).await;
    assert_eq!(status, 409);
    assert_eq!(ended["type"], "/problems/not-applicable");

    // The other ones.
    for action in [
        json!({"kind": "did_not_happen", "step": "pay"}),
        json!({"kind": "close"}),
    ] {
        let (status, _) = desk.act(KIM, "r-2", action).await;
        assert_eq!(status, 200);
        let (status, _) = desk.act(LEE, "r-2", json!({"kind": "reject"})).await;
        assert_eq!(status, 200);
    }
    desk.act(KIM, "r-2", json!({"kind": "did_not_happen", "step": "pay"}))
        .await;
    desk.act(LEE, "r-2", json!({"kind": "approve"})).await;
    desk.client.wait(&refund(), "r-2").await.unwrap();
    let restart = json!({"kind": "restart", "new_id": "r-3"});
    let (_, acted) = desk.act(KIM, "r-2", restart).await;
    assert_eq!(acted["outcome"], "applied");
    let again = desk.get(KIM, "/v1/executions/r-3").await;
    assert_eq!(again["execution"]["tenant"], "blue");

    let (status, _) = desk.act(KIM, "r-3", json!({"kind": "odd"})).await;
    assert_eq!(status, 400);
    let (status, _) = desk
        .act(KIM, "r-3", json!({"kind": "close", "step": "pay"}))
        .await;
    assert_eq!(status, 400);
}

#[tokio::test(start_paused = true)]
async fn ins_010_pause_and_cancel() {
    let desk = Desk::new().await;
    for what in ["pause", "resume", "cancel"] {
        let path = format!("/v1/executions/r-1/{what}");
        let (status, _) = desk.post(KIM, &path, Value::Null).await;
        assert_eq!(status, 204);
        let history = desk.get(KIM, "/v1/executions/r-1/history").await;
        let last = history["items"].as_array().unwrap().last().unwrap();
        assert_eq!(
            (&last["what"], &last["detail"]),
            (&json!("requested"), &json!(what))
        );
        assert_eq!(last["by"]["subject"], "kim");
        let path = format!("/v1/executions/no/{what}");
        assert_eq!(desk.post(KIM, &path, Value::Null).await.0, 404);
    }
}

#[tokio::test(start_paused = true)]
async fn ins_011_what_the_store_takes() {
    let desk = Desk::new().await;
    let store = desk.get(ANN, "/v1/store").await;
    assert_eq!(
        (&store["mode"], &store["is_done"]),
        (&json!("open"), &json!(false))
    );
    let set = async |token, mode: &str, reason: &str| {
        let mode = json!({"mode": mode, "reason": reason});
        desk.ask(token, Method::PUT, "/v1/store/mode", mode).await.0
    };
    assert_eq!(set(RED, "stopped", "I want it").await, 403);
    assert_eq!(set(ANN, "stopped", "I want it").await, 403);
    assert_eq!(set(KIM, "stopped", " ").await, 409);
    assert_eq!(set(KIM, "odd", "I want it").await, 400);
    for mode in ["stopped", "draining"] {
        assert_eq!(set(KIM, mode, "we move").await, 204);
        let store = desk.get(ANN, "/v1/store").await;
        assert_eq!(
            (&store["mode"], &store["reason"]),
            (&json!(mode), &json!("we move"))
        );
        assert_eq!(store["by"]["subject"], "kim");
        assert!(store["at"].is_string());
    }
    assert_eq!(desk.get(RED, "/v1/store").await["by"], Value::Null);
    let settle = json!({"kind": "did_not_happen", "step": "pay"});
    for id in ["r-1", "r-2"] {
        desk.act(KIM, id, settle.clone()).await;
        desk.act(LEE, id, json!({"kind": "approve"})).await;
        desk.client.wait(&refund(), id).await.unwrap();
    }
    assert_eq!(desk.get(ANN, "/v1/store").await["is_done"], true);
    assert_eq!(set(KIM, "open", "we have moved").await, 204);
    assert_eq!(desk.client.mode().await.unwrap().mode, Mode::Open);
}

#[tokio::test(start_paused = true)]
async fn ins_012_a_schedule_is_held() {
    let desk = Desk::new().await;
    let one = async || desk.get(ANN, "/v1/schedules").await["items"][0].clone();
    let now = one().await;
    assert_eq!(
        (&now["name"], &now["workflow"]),
        (&json!("nightly"), &json!("refund"))
    );
    assert_eq!(
        (&now["is_held"], &now["has_runner"]),
        (&json!(false), &json!(true))
    );
    assert!(now["next"].as_str().unwrap().contains("T03:00:00"), "{now}");
    let path = "/v1/schedules/nightly/hold";
    let (status, _) = desk
        .post(KIM, path, json!({"reason": "the bank moves"}))
        .await;
    assert_eq!(status, 204);
    let now = one().await;
    assert_eq!(
        (&now["is_held"], &now["by"]["subject"]),
        (&json!(true), &json!("kim"))
    );
    assert_eq!(now["reason"], "the bank moves");
    let path = "/v1/schedules/nightly/release";
    assert_eq!(desk.post(KIM, path, Value::Null).await.0, 204);
    assert_eq!(one().await["is_held"], false);
    for (name, expected) in [("nightly", 409), ("other", 404)] {
        let path = format!("/v1/schedules/{name}");
        let (status, _) = desk.ask(KIM, Method::DELETE, &path, Value::Null).await;
        assert_eq!(status, expected, "{name}");
    }
}

#[tokio::test(start_paused = true)]
async fn ins_013_runners_and_definitions() {
    let desk = Desk::new().await;
    let runners = desk.get(ANN, "/v1/runners").await;
    let runner = &runners["items"][0];
    assert!(!runner["name"].as_str().unwrap().is_empty());
    assert!(runner["seen_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(runner["workflows"][0]["workflow"], "refund");
    assert_eq!(desk.get(RED, "/v1/runners").await["items"][0]["name"], "");

    let plans = desk.get(ANN, "/v1/plans").await;
    let one = desk.get(ANN, "/v1/executions/r-1/definition").await;
    assert_eq!(plans["items"], json!([one]));
    assert_eq!(one["fingerprint"], runner["workflows"][0]["fingerprint"]);
    assert_eq!(one["plan"]["name"], "refund");
}

#[tokio::test(start_paused = true)]
async fn ins_014_what_this_build_cannot_go_on_with() {
    let desk = Desk::new().await;
    let fits = desk.get(KIM, "/v1/check").await;
    assert_eq!(fits, json!({"fit": 2, "unfit": []}));
    for token in [ANN, RED] {
        let (status, _) = desk.ask(token, Method::GET, "/v1/check", Value::Null).await;
        assert_eq!(status, 403);
    }

    let other = Flow::new("refund").step("send", pay).build();
    let runner = Runner::new(&desk.client, (), Flows::new().with(other));
    // One more that has nothing to do with it.
    let idle = Runner::new(&desk.client, (), Flows::new());
    let inspector = Inspector::new(&desk.client, credentials())
        .runner(runner.handle())
        .runner(idle.handle());
    let next = Desk {
        client: desk.client.clone(),
        endpoint: inspector.into(),
    };
    let found = next.get(KIM, "/v1/check").await;
    assert_eq!(found["fit"], 0);
    let fits = Runner::new(&desk.client, (), flows());
    let inspector = Inspector::new(&desk.client, credentials())
        .runner(fits.handle())
        .runner(idle.handle());
    let both = Desk {
        client: desk.client.clone(),
        endpoint: inspector.into(),
    };
    assert_eq!(both.get(KIM, "/v1/check").await["fit"], 2);
    assert_eq!(found["unfit"][0]["execution"], "r-1");
    assert_eq!(found["unfit"][0]["workflow"], "refund");
    assert!(found["unfit"][0]["reason"].is_string());

    let knows_none = Desk {
        client: desk.client.clone(),
        endpoint: Inspector::new(&desk.client, credentials()).into(),
    };
    let (status, _) = knows_none
        .ask(KIM, Method::GET, "/v1/check", Value::Null)
        .await;
    assert_eq!(status, 404);
}

fn document() -> ranvier_openapi::Document {
    let routes: Routes<Inspector<MemoryStore>> = crate::routes::routes();
    let api = ranvier_openapi::OpenApi::new("Ranvier operations", "v1").description(
        "A credential that may act for others says for whom with these headers, each \
         percent-encoded: `ranvier-for` has the name of the person, `ranvier-for-tenant` their \
         tenant or `*` for all, and `ranvier-for-roles` their roles with commas between them.",
    );
    api.document(&routes.contracts()).unwrap()
}

/// `UPDATE_OPENAPI=1 cargo test -p ranvier-inspector` writes it. Only add to it: what
/// clients read does not change its meaning within a version.
#[test]
fn ins_015_the_document_is_current() {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/openapi/v1.json");
    if std::env::var_os("UPDATE_OPENAPI").is_some() {
        document().write_file(file).unwrap();
    }
    document().check_file(file).unwrap();
}

/// The document that each release had is in `openapi/before`. Copy it there with the release.
#[test]
fn ins_015_only_something_new_since_every_release() {
    let now = document();
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/openapi/before");
    let mut releases = 0;
    for file in std::fs::read_dir(directory).unwrap() {
        let file = file.unwrap().path();
        let text = std::fs::read_to_string(&file).unwrap();
        let before = serde_json::from_str(&text).unwrap();
        let mut lost = Vec::new();
        missing(&before, now.value(), "", &mut lost);
        asked(&before, now.value(), &mut lost);
        assert!(lost.is_empty(), "{}: {lost:#?}", file.display());
        releases += 1;
    }
    assert!(releases > 0);
}

/// What of `before` is not in `now`, but for the texts for people.
fn missing(before: &Value, now: &Value, at: &str, lost: &mut Vec<String>) {
    match (before, now) {
        (Value::Object(before), Value::Object(now)) => {
            for (name, value) in before {
                let at = format!("{at}/{name}");
                let is_text = matches!(&**name, "description" | "summary") && value.is_string();
                match now.get(name) {
                    _ if is_text => {}
                    Some(now) => missing(value, now, &at, lost),
                    None => lost.push(at),
                }
            }
        }
        (Value::Array(before), Value::Array(now)) => {
            for value in before {
                let is_there = now.iter().any(|now| {
                    let mut lost = Vec::new();
                    missing(value, now, "", &mut lost);
                    lost.is_empty()
                });
                if !is_there {
                    lost.push(format!("{at}: {value}"));
                }
            }
        }
        (before, now) if before == now => {}
        (before, now) => lost.push(format!("{at}: {before} is {now}")),
    }
}

/// What a client has to send now and did not have to `before`.
fn asked(before: &Value, now: &Value, lost: &mut Vec<String>) {
    let paths = before["paths"].as_object().unwrap();
    let operations = paths.iter().flat_map(|(path, item)| {
        let methods = item.as_object().unwrap().iter();
        methods.map(move |(method, operation)| (path, method, operation))
    });
    for (path, method, old) in operations {
        let new = &now["paths"][path][method];
        let required = |operation: &Value| {
            let all = operation["parameters"].as_array().cloned();
            let all = all.unwrap_or_default().into_iter();
            all.filter(|it| it["required"] == true).count()
        };
        if required(new) > required(old) || new["security"] != old["security"] {
            lost.push(format!("{method} {path} asks for more"));
        }
        for (kind, content) in old["requestBody"]["content"]
            .as_object()
            .into_iter()
            .flatten()
        {
            let new = &new["requestBody"]["content"][kind]["schema"];
            must_have(
                before,
                &content["schema"],
                now,
                new,
                &format!("{method} {path}"),
                lost,
            );
        }
    }
}

/// The fields a body has to have, in every object in it.
fn must_have(
    before: &Value,
    old: &Value,
    now: &Value,
    new: &Value,
    at: &str,
    lost: &mut Vec<String>,
) {
    let resolve = |document: &Value, schema: &Value| match schema["$ref"].as_str() {
        Some(name) => document
            .pointer(name.trim_start_matches('#'))
            .unwrap()
            .clone(),
        None => schema.clone(),
    };
    let (old, new) = (resolve(before, old), resolve(now, new));
    let count = |schema: &Value| schema["required"].as_array().map_or(0, Vec::len);
    if count(&new) > count(&old) {
        lost.push(format!("{at} has to have more: {}", new["required"]));
    }
    for (name, field) in old["properties"].as_object().into_iter().flatten() {
        let at = format!("{at}/{name}");
        must_have(before, field, now, &new["properties"][name], &at, lost);
    }
    for word in ["oneOf", "anyOf", "allOf"] {
        let (old, new) = (old[word].as_array(), new[word].as_array());
        for (old, new) in old.into_iter().flatten().zip(new.into_iter().flatten()) {
            must_have(before, old, now, new, at, lost);
        }
    }
}

/// It finds what it is for.
#[test]
fn ins_015_what_is_not_only_new_is_found() {
    let before = json!({"paths": {"/a": {"post": {
        "parameters": [{"name": "x", "description": "old"}],
        "security": [{"bearer": []}],
        "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/s"}}}},
    }}}, "s": {"properties": {"p": {"type": "string"}, "q": {"enum": ["a"]}}, "required": ["p"]}});
    let found = |pointer: &str, value: Value| {
        let mut now = before.clone();
        *now.pointer_mut(pointer).unwrap() = value;
        let mut lost = Vec::new();
        missing(&before, &now, "", &mut lost);
        asked(&before, &now, &mut lost);
        !lost.is_empty()
    };
    let post = "/paths/~1a/post";
    for (pointer, value) in [
        ("/s/properties", json!({"p": {"type": "string"}})),
        ("/s/properties/p/type", json!("integer")),
        ("/s/properties/q/enum", json!(["b"])),
        ("/s/required", json!(["p", "q"])),
        ("/s/required", json!([])),
        (&*format!("{post}/parameters"), json!([])),
        (
            &format!("{post}/parameters"),
            json!([{"name": "x"}, {"name": "y", "required": true}]),
        ),
        (
            &format!("{post}/security"),
            json!([{"bearer": []}, {"other": []}]),
        ),
    ] {
        assert!(found(pointer, value.clone()), "{pointer} {value}");
    }
    for (pointer, value) in [
        ("/s/properties/q/enum", json!(["b", "a"])),
        (
            "/s/properties",
            json!({"p": {"type": "string"}, "q": {"enum": ["a"]}, "r": {}}),
        ),
        (
            &*format!("{post}/parameters"),
            json!([{"name": "x", "description": "new"}, {"name": "y"}]),
        ),
    ] {
        assert!(!found(pointer, value.clone()), "{pointer} {value}");
    }
}

/// The words of the library are the ones that the document has.
#[tokio::test(start_paused = true)]
async fn ins_015_every_word_is_in_the_document() {
    let document = document();
    let words = |name: &str| {
        let schema = &document.value()["components"]["schemas"][name];
        let many = schema["oneOf"].as_array().into_iter().flatten();
        let one = many.clone().filter_map(|it| it["const"].as_str());
        let lists = many.chain([schema]).filter_map(|it| it["enum"].as_array());
        let lists = lists.flatten().filter_map(Value::as_str);
        let all: Vec<_> = one.chain(lists).map(ToOwned::to_owned).collect();
        assert!(all.len() > 2, "{name}: {schema}");
        all
    };
    let phases = words("Phase");
    for phase in [
        ranvier::Phase::Ready,
        ranvier::Phase::Running,
        ranvier::Phase::Waiting,
        ranvier::Phase::Paused,
        ranvier::Phase::Held,
        ranvier::Phase::Completed,
        ranvier::Phase::Failed,
        ranvier::Phase::Cancelled,
        ranvier::Phase::Closed,
    ] {
        assert!(phases.contains(&phase.to_string()), "{phase}");
        let phase: seen::Phase = serde_json::from_value(json!(phase)).unwrap();
        assert!(phases.contains(&ranvier::Phase::from(phase).to_string()));
    }
    let desk = Desk::new().await;
    let seen = desk.get(ANN, "/v1/executions/r-1").await;
    for offer in seen["offers"].as_array().unwrap() {
        let word = offer["action"].as_str().unwrap().to_owned();
        assert!(words("OfferKind").contains(&word), "{word}");
    }
    let word = seen["steps"][0]["state"].as_str().unwrap().to_owned();
    assert!(words("StepState").contains(&word), "{word}");
}

#[tokio::test(start_paused = true)]
async fn ins_016_the_log_says_why() {
    let error = ranvier::StoreError::Corrupt("a secret".to_owned());
    let problem = crate::routes::of_store(error);
    assert_eq!(problem.status(), 500);
    assert!(!format!("{problem:?}").contains("secret"), "{problem:?}");
    let problem = crate::routes::of_store(ranvier::StoreError::Unavailable);
    assert_eq!(problem.status(), StatusCode::SERVICE_UNAVAILABLE.as_u16());
}
