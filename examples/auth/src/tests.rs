use super::*;
use ranvier::{End, Outcome};
use ranvier_http::{Body, ClientIp, Endpoint};
use serde::de::DeserializeOwned;
use tokio::sync::oneshot;

const LEE: &[(&str, &str)] = &[("authorization", "Bearer key-of-lee")];
const KIM: &[(&str, &str)] = &[("authorization", "Bearer key-of-kim")];

fn app() -> (Client<MemoryStore>, Endpoint) {
    let client = Client::new(MemoryStore::new());
    let people = [("key-of-lee", "lee", false), ("key-of-kim", "kim", true)];
    let app = App::new(client.clone(), &people);
    (client, routes().with_state(Arc::new(app)))
}

async fn ask(at: &Endpoint, what: &str, headers: &[(&str, &str)], body: &str) -> Response {
    let (method, path) = what.split_once(' ').unwrap();
    let mut request = http::Request::builder().method(method).uri(path);
    request = request.header("content-type", "application/json");
    // A server would say it.
    request = request.extension(ClientIp([127, 0, 0, 1].into()));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let body = Body::from(body.to_owned());
    at.ask(request.body(body).unwrap()).await
}

async fn read<T: DeserializeOwned>(mut answer: Response) -> T {
    let body = answer.body_mut().read(10_000).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn a_browser_gets_a_session() {
    let (_, app) = app();
    assert_eq!(ask(&app, "GET /me", &[], "").await.status(), 401);
    let wrong = ask(&app, "POST /session", &[], r#"{"key": "?"}"#).await;
    assert_eq!(wrong.status(), 401);
    assert!(!wrong.headers().contains_key("set-cookie"));

    let signed = ask(&app, "POST /session", &[], r#"{"key": "key-of-lee"}"#).await;
    assert_eq!(signed.status(), 200);
    assert_eq!(signed.headers()["x-frame-options"], "DENY");
    let cookie = signed.headers()["set-cookie"].to_str().unwrap();
    let session = cookie.split(';').next().unwrap();
    let headers = [("cookie", session)];
    let user: User = read(ask(&app, "GET /me", &headers, "").await).await;
    assert_eq!((&*user.name, user.is_manager), ("lee", false));

    // The page of somebody else makes the browser send the cookie too.
    let elsewhere = [("cookie", session), ("sec-fetch-site", "cross-site")];
    let refused = ask(&app, "DELETE /session", &elsewhere, "").await;
    assert_eq!(refused.status(), 403);
    assert_eq!(ask(&app, "GET /me", &headers, "").await.status(), 200);

    assert_eq!(
        ask(&app, "DELETE /session", &headers, "").await.status(),
        204
    );
    assert_eq!(ask(&app, "GET /me", &headers, "").await.status(), 401);
}

#[tokio::test]
async fn a_manager_answers_somebody_else() {
    let (client, app) = app();
    let (stop, stopped) = oneshot::channel::<()>();
    let runner = Runner::new(&client, (), Flows::new().with(days_off()));
    let runner = tokio::spawn(runner.run(async { _ = stopped.await }));

    let days = r#"{"days": 3}"#;
    for who in [LEE, KIM] {
        let asked = ask(&app, "PUT /requests/easter", who, days).await;
        assert_eq!(asked.status(), 202);
    }
    let named = ask(&app, "PUT /requests/a%2Fb", LEE, days).await;
    assert_eq!(named.status(), 400);
    let answer = async |who, name, yes: bool| {
        let what = format!("PUT /manager/requests/{name}/easter");
        let body = format!(r#"{{"granted": {yes}}}"#);
        ask(&app, &what, who, &body).await.status().as_u16()
    };
    assert_eq!(answer(LEE, "lee", true).await, 403, "no manager");
    assert_eq!(answer(KIM, "kim", true).await, 403, "their own");
    assert_eq!(answer(KIM, "ann", true).await, 404);
    assert_eq!(answer(KIM, "lee", true).await, 204);
    let outcome = client.wait(&days_off(), "lee:easter").await.unwrap();
    assert_eq!(outcome, Outcome::Ended(End::Completed(3)));

    let standing: Standing = read(ask(&app, "GET /requests/easter", LEE, "").await).await;
    assert_eq!(standing.state, "completed");
    assert_eq!(ask(&app, "GET /requests/may", LEE, "").await.status(), 404);

    // The journal says who it was.
    let started = client.explain("lee:easter").await.unwrap();
    assert_eq!(started.summary.caller.subject, "lee");
    drop(stop);
    runner.await.unwrap().unwrap();
}

/// Clients know from the document how to sign in, and what is only for managers.
#[test]
fn the_document_says_who_may() {
    let document = ranvier_openapi::OpenApi::new("Days off", "1.0.0");
    let document = document.document(&routes().contracts()).unwrap();
    let paths = &document.value()["paths"];
    let either = serde_json::json!([{"__Host-session": []}, {"bearer": []}]);
    let me = &paths["/me"]["get"];
    assert_eq!(me["security"], either);
    assert!(me["responses"]["401"].is_object() && me["responses"]["403"].is_null());
    let decide = &paths["/manager/requests/{name}/{request}"]["put"];
    assert_eq!(decide["security"], either);
    let refused = decide["responses"]["403"]["description"].as_str().unwrap();
    assert!(refused.contains("only for managers") && refused.contains("another site"));
    assert!(paths["/session"]["post"]["security"].is_null());
}

#[tokio::test]
async fn nobody_tries_many_keys() {
    let (_, app) = app();
    for _ in 0..10 {
        let wrong = ask(&app, "POST /session", &[], r#"{"key": "?"}"#).await;
        assert_eq!(wrong.status(), 401);
    }
    let right = ask(&app, "POST /session", &[], r#"{"key": "key-of-lee"}"#).await;
    assert_eq!(right.status(), 429);
    assert_eq!(right.headers()["retry-after"], "6");
    assert_eq!(ask(&app, "GET /me", LEE, "").await.status(), 200);
}
