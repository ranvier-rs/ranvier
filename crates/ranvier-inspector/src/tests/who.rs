//! Who may ask.

use super::*;

#[tokio::test(start_paused = true)]
async fn ins_001_nobody_without_a_credential() {
    let desk = Desk::new().await;
    let every = [
        (Method::GET, "/"),
        (Method::GET, "/v1/executions"),
        (Method::GET, "/v1/executions/r-1"),
        (Method::POST, "/v1/executions/r-1/actions"),
        (Method::POST, "/v1/executions/r-1/cancel"),
        (Method::PUT, "/v1/store/mode"),
        (Method::GET, "/v1/check"),
        (Method::DELETE, "/v1/store"),
    ];
    let nobody = "nobody-has-this-token-and-it-is-long";
    let schemes = [
        None,
        Some(format!("Bearer {nobody}")),
        Some(format!("Basic {KIM}")),
        Some(KIM.to_owned()),
        Some("Bearer".to_owned()),
    ];
    for (method, path) in every {
        for said in &schemes {
            let said = said.iter().map(|said| ("authorization", said.clone()));
            let said: Vec<_> = said.collect();
            let answer = ask(&desk.endpoint, method.clone(), path, &said, json!({})).await;
            assert_eq!(answer.status(), 401, "{method} {path} {said:?}");
            assert_eq!(answer.headers()["www-authenticate"], "Bearer");
        }
    }
    let answer = ask(&desk.endpoint, Method::GET, "/healthz", &[], Value::Null).await;
    assert_eq!(answer.status(), 204);
    let headers = [("authorization", format!("bearer {KIM}"))];
    let answer = ask(&desk.endpoint, Method::GET, "/", &headers, Value::Null).await;
    assert_eq!(answer.status(), 200);
}

fn fault(json: Value) -> String {
    Credentials::read(&json.to_string())
        .unwrap_err()
        .to_string()
}

#[test]
fn ins_002_credentials_that_are_none() {
    for (json, why) in [
        (json!([]), "there is no credential"),
        (
            json!([{"token": "short", "subject": "kim", "tenant": "red"}]),
            "\"kim\": a token has fewer than 32",
        ),
        (
            json!([{"token": format!("{KIM} "), "subject": "kim", "tenant": "red"}]),
            "a header cannot have",
        ),
        (
            json!([{"token": KIM, "subject": "", "tenant": "red"}]),
            "has no subject",
        ),
        (
            json!([{"token": KIM, "subject": "ranvier:system", "tenant": "red"}]),
            "belongs to the library",
        ),
        (
            json!([{"token": KIM, "subject": "kim"}]),
            "does not say that it is for all",
        ),
        (
            json!([{"token": KIM, "subject": "kim", "tenant": "red", "all_tenants": true}]),
            "is for all of them",
        ),
        (
            json!([{"token": KIM, "subject": "kim", "tenant": "red"}, {"token": KIM, "subject": "lee", "tenant": "red"}]),
            "the same token",
        ),
        (
            json!([{"token": KIM, "subject": "kim", "tenant": "red", "acts_for": {}}]),
            "either `tenants` or `all_tenants`",
        ),
        (
            json!([{"token": KIM, "subject": "kim", "tenant": "red", "acts_for": {"tenants": ["red"], "all_tenants": true}}]),
            "either `tenants` or `all_tenants`",
        ),
        (
            json!([{"token": KIM, "subject": "kim", "tenant": "red", "role": "operator"}]),
            "line 1, column ",
        ),
        (json!({KIM: "kim"}), "line 1, column "),
        (json!([KIM]), "line 1, column "),
    ] {
        let text = fault(json);
        assert!(text.contains(why), "{text}");
        assert!(!text.contains(KIM), "{text}");
    }
    let old_and_new = [
        Credential::new(KIM, Caller::new("kim")).all_tenants(),
        Credential::new(LEE, Caller::new("kim")).all_tenants(),
    ];
    let both = Credentials::new(old_and_new).unwrap();
    let client = Client::new(MemoryStore::new());
    let text = format!("{both:?} {:?}", Inspector::new(&client, both.clone()));
    assert!(text.contains("kim") && !text.contains(KIM), "{text}");
}

#[tokio::test(start_paused = true)]
async fn ins_003_who_may_change_something() {
    let desk = Desk::new().await;
    let changes = [
        (Method::POST, "/v1/executions/r-1/cancel", Value::Null),
        (Method::POST, "/v1/executions/r-1/pause", Value::Null),
        (Method::POST, "/v1/executions/r-1/resume", Value::Null),
        (
            Method::PUT,
            "/v1/store/mode",
            json!({"mode": "stopped", "reason": "no"}),
        ),
        (
            Method::POST,
            "/v1/schedules/nightly/hold",
            json!({"reason": "no"}),
        ),
        (Method::POST, "/v1/schedules/nightly/release", Value::Null),
        (Method::DELETE, "/v1/schedules/nightly", Value::Null),
    ];
    let before = desk.get(KIM, "/v1/executions/r-1").await;
    for (method, path, body) in changes {
        for token in [ANN, BOT] {
            let (status, _) = desk.ask(token, method.clone(), path, body.clone()).await;
            assert_eq!(status, 403, "{method} {path}");
        }
    }
    let again = json!({"kind": "run_again", "step": "pay"});
    assert_eq!(desk.act(ANN, "r-1", again.clone()).await.0, 403);
    assert_eq!(desk.get(KIM, "/v1/executions/r-1").await, before);

    let (status, acted) = desk.act(BOT, "r-1", again.clone()).await;
    assert_eq!((status, &acted["outcome"]), (200, &json!("proposed")));
    assert_eq!(desk.act(BOT, "r-1", json!({"kind": "reject"})).await.0, 200);
    desk.act(KIM, "r-1", again).await;
    assert_eq!(
        desk.act(BOT, "r-1", json!({"kind": "approve"})).await.0,
        403
    );
}

#[tokio::test(start_paused = true)]
async fn ins_004_the_executions_of_a_tenant() {
    let desk = Desk::new().await;
    assert_eq!(ids(&desk.get(RED, "/v1/executions").await), ["r-1"]);
    let page = desk.get(RED, "/v1/executions?tenant=blue").await;
    assert!(ids(&page).is_empty());
    let answer = async |id: &str, what: &str| {
        let path = format!("/v1/executions/{id}{what}");
        desk.ask(RED, Method::GET, &path, Value::Null).await
    };
    for what in ["", "/history", "/definition"] {
        assert_eq!(answer("r-1", what).await.0, 200);
        let other = answer("r-2", what).await;
        assert_eq!(other.0, 404);
        assert_eq!(other, answer("r-9", what).await);
    }
    let path = "/v1/executions/r-2/cancel";
    assert_eq!(desk.post(RED, path, Value::Null).await.0, 404);
    let again = json!({"kind": "run_again", "step": "pay"});
    assert_eq!(desk.act(RED, "r-2", again).await.0, 404);
}

/// The web asks with these headers.
async fn web(
    desk: &Desk,
    headers: &[(&str, &str)],
    method: Method,
    path: &str,
    body: Value,
) -> (u16, Value) {
    let mut all = vec![("authorization", format!("Bearer {WEB}"))];
    all.extend(
        headers
            .iter()
            .map(|(name, value)| (*name, (*value).to_owned())),
    );
    read(ask(&desk.endpoint, method, path, &all, body).await).await
}

#[tokio::test(start_paused = true)]
async fn ins_005_a_credential_acts_for_a_person() {
    let desk = Desk::new().await;
    let person = [
        ("ranvier-for", "%EA%B9%80%2C%20kim"),
        ("ranvier-for-tenant", "red"),
        ("ranvier-for-roles", "admin, operator"),
    ];
    let (_, about) = web(&desk, &person, Method::GET, "/", Value::Null).await;
    let you = json!({"subject": "김, kim", "via": "web", "agent": false, "tenant": "red", "roles": ["operator"], "may_approve": false});
    assert_eq!(about["you"], you);
    let path = "/v1/executions/r-1/pause";
    assert_eq!(
        web(&desk, &person, Method::POST, path, Value::Null).await.0,
        204
    );
    let history = desk.get(KIM, "/v1/executions/r-1/history").await;
    let last = history["items"].as_array().unwrap().last().unwrap();
    assert_eq!(last["by"]["subject"], "김, kim");
    assert_eq!(last["by"]["via"], "web");

    // Without the role they only look, although the credential itself has it.
    assert_eq!(
        web(&desk, &person[..2], Method::POST, path, Value::Null)
            .await
            .0,
        403
    );
    let person = ("ranvier-for", "kim");
    for (headers, expected) in [
        (vec![person, ("ranvier-for-tenant", "blue")], 403),
        (vec![person, ("ranvier-for-tenant", "*")], 403),
        (vec![person, ("ranvier-for-tenant", "%2A")], 403),
        (vec![person], 400),
        (vec![("ranvier-for-tenant", "red")], 400),
        (vec![("ranvier-for-roles", "operator")], 400),
        (vec![person, person, ("ranvier-for-tenant", "red")], 400),
        (
            vec![("ranvier-for", "%FF"), ("ranvier-for-tenant", "red")],
            400,
        ),
        (
            vec![("ranvier-for", ""), ("ranvier-for-tenant", "red")],
            403,
        ),
        (
            vec![
                ("ranvier-for", "ranvier:system"),
                ("ranvier-for-tenant", "red"),
            ],
            403,
        ),
        (vec![], 200),
    ] {
        let (status, _) = web(&desk, &headers, Method::GET, "/", Value::Null).await;
        assert_eq!(status, expected, "{headers:?}");
    }
    let headers = [
        ("authorization", format!("Bearer {KIM}")),
        ("ranvier-for", "lee".to_owned()),
        ("ranvier-for-tenant", "red".to_owned()),
    ];
    let answer = ask(&desk.endpoint, Method::GET, "/", &headers, Value::Null).await;
    assert_eq!(answer.status(), 403);
}

#[tokio::test(start_paused = true)]
async fn ins_005_for_whom_a_credential_reaches_everybody() {
    let mut bound = Caller::new("bound");
    bound.tenant = Some("red".to_owned());
    let credentials = Credentials::new([
        Credential::new(WEB, Caller::new("web"))
            .all_tenants()
            .acts_for(Delegation::everywhere()),
        Credential::new(RED, bound).acts_for(Delegation::everywhere()),
    ]);
    let client = Client::new(MemoryStore::new());
    let endpoint = Endpoint::from(Inspector::new(&client, credentials.unwrap()));
    for (token, tenant, expected) in [
        (WEB, "*", Some(Value::Null)),
        (WEB, "%2A", Some(json!("*"))),
        (WEB, "blue", Some(json!("blue"))),
        (RED, "red", Some(json!("red"))),
        (RED, "*", None),
        (RED, "blue", None),
    ] {
        let headers = [
            ("authorization", format!("Bearer {token}")),
            ("ranvier-for", "kim".to_owned()),
            ("ranvier-for-tenant", tenant.to_owned()),
        ];
        let answer = ask(&endpoint, Method::GET, "/", &headers, Value::Null).await;
        let (status, about) = read(answer).await;
        assert_eq!(status, if expected.is_some() { 200 } else { 403 });
        assert_eq!(about["you"].get("tenant").cloned(), expected, "{tenant}");
    }
}

#[tokio::test(start_paused = true)]
async fn ins_006_approving_for_somebody() {
    let desk = Desk::new().await;
    let person = |name| {
        [
            ("ranvier-for", name),
            ("ranvier-for-tenant", "red"),
            ("ranvier-for-roles", "operator"),
        ]
    };
    let again = json!({"kind": "run_again", "step": "pay"});
    let path = "/v1/executions/r-1/actions";
    let decide = async |desk: &Desk, name, action: Value| {
        let now = desk.get(KIM, "/v1/executions/r-1").await;
        let revision = &now["execution"]["revision"];
        let body = json!({"revision": revision, "action": action, "reason": "yes"});
        web(desk, &person(name), Method::POST, path, body).await.0
    };
    let may_approve = async |desk: &Desk, name| {
        let (_, about) = web(desk, &person(name), Method::GET, "/", Value::Null).await;
        about["you"]["may_approve"].clone()
    };
    let approve = json!({"kind": "approve"});
    assert_eq!(may_approve(&desk, "two").await, false);
    for (token, expected) in [(KIM, true), (RED, true), (ANN, false), (BOT, false)] {
        let about = desk.get(token, "/").await;
        assert_eq!(about["you"]["may_approve"], expected, "{token}");
    }
    assert_eq!(decide(&desk, "one", again).await, 200);
    assert_eq!(decide(&desk, "two", approve.clone()).await, 403);

    let scope = Delegation::in_tenants(["red"]).roles(["operator"]);
    let all = Credentials::new([
        Credential::new(WEB, Caller::new("web"))
            .all_tenants()
            .acts_for(scope.approvals()),
        Credential::new(KIM, Caller::new("kim")).all_tenants(),
    ]);
    let inspector = Inspector::new(&desk.client, all.unwrap());
    let report = check(Profile::Production, &[&inspector], &[]).unwrap_err();
    assert_eq!(report.findings[0].id, "delegated-approval");
    let other = Desk {
        client: desk.client.clone(),
        endpoint: inspector.into(),
    };
    assert_eq!(may_approve(&other, "two").await, true);
    assert_eq!(decide(&other, "one", approve.clone()).await, 403);
    assert_eq!(decide(&other, "two", approve).await, 200);

    let inspector = Inspector::new(&desk.client, credentials());
    assert!(check(Profile::Production, &[&inspector], &[]).is_ok());
    let file = json!([{"token": KIM, "subject": "kim", "all_tenants": true,
        "acts_for": {"all_tenants": true, "approvals": true}}]);
    let read = Credentials::read(&file.to_string()).unwrap();
    assert!(read.approve_for_others());
}

#[tokio::test(start_paused = true)]
async fn ins_007_the_page_of_another_site() {
    let desk = Desk::new().await;
    let ask = async |method, path, more: (&'static str, &str)| {
        let headers = [
            ("host", "localhost:9090".to_owned()),
            ("authorization", format!("Bearer {KIM}")),
            (more.0, more.1.to_owned()),
        ];
        ask(&desk.endpoint, method, path, &headers, Value::Null).await
    };
    let pause = "/v1/executions/r-1/pause";
    for from in [
        ("origin", "https://evil.example"),
        ("sec-fetch-site", "cross-site"),
    ] {
        assert_eq!(ask(Method::POST, pause, from).await.status(), 403);
        let answer = ask(Method::GET, "/v1/executions", from).await;
        let name = "access-control-allow-origin";
        assert!(!answer.headers().contains_key(name));
        assert_eq!(answer.headers()["x-content-type-options"], "nosniff");
    }
    let own = ("origin", "http://localhost:9090");
    assert_eq!(ask(Method::POST, pause, own).await.status(), 204);
}
