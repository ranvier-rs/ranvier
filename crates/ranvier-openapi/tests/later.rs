//! What 0.61 has added is in the documents, all of it in one application.
#![allow(clippy::unwrap_used)]

use ranvier_http::{
    Bearer, Body, BodyLimit, ETag, File, IfMatch, Json, NoContent, Parts, Problem, Routes, State,
    Switched, Tokens, WebSocket, http,
};
use ranvier_openapi::OpenApi;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

#[derive(Clone, Deserialize)]
struct User {
    sub: String,
}

struct App {
    name: Mutex<String>,
    tokens: Tokens,
}

impl AsRef<Tokens> for App {
    fn as_ref(&self) -> &Tokens {
        &self.tokens
    }
}

#[derive(JsonSchema)]
#[expect(dead_code, reason = "it is only for the contract")]
struct Photo {
    title: String,
    file: File,
}

#[derive(Serialize, JsonSchema)]
struct Uploaded {
    bytes: Vec<usize>,
}

async fn upload(mut form: Parts<Photo>) -> Result<Json<Uploaded>, Problem> {
    let mut bytes = Vec::new();
    while let Some(mut part) = form.next().await? {
        bytes.push(part.read(1000).await?.len());
    }
    Ok(Json(Uploaded { bytes }))
}

async fn me(Bearer(user): Bearer<User>) -> Json<String> {
    Json(user.sub)
}

async fn name(State(app): State<App>) -> (ETag, Json<String>) {
    let name = app.name.lock().unwrap().clone();
    (ETag::of(&name), Json(name))
}

async fn rename(
    State(app): State<App>,
    seen: IfMatch,
    Json(new): Json<String>,
) -> Result<NoContent, Problem> {
    let mut name = app.name.lock().unwrap();
    seen.is(&ETag::of(&*name))?;
    *name = new;
    Ok(NoContent)
}

async fn talk(asked: WebSocket) -> Switched {
    asked.run(async |mut socket| {
        while let Some(message) = socket.receive().await {
            _ = socket.send(message).await;
        }
    })
}

fn routes() -> Routes<App> {
    Routes::new()
        .post("/photos", upload)
        .get("/me", me)
        .get("/name", name)
        .put("/name", rename)
        .get("/talk", talk)
        .policy(BodyLimit(1000))
}

#[test]
fn all_of_it_is_in_the_document() {
    let document = OpenApi::new("Later", "1").document(&routes().contracts());
    let document = document.unwrap();
    let paths = &document.value()["paths"];
    let statuses = |operation: &serde_json::Value| {
        let answers = operation["responses"].as_object().unwrap();
        answers.keys().cloned().collect::<Vec<_>>().join(" ")
    };
    let photos = &paths["/photos"]["post"];
    let form = &photos["requestBody"]["content"]["multipart/form-data"]["schema"];
    assert_eq!(form["$ref"], "#/components/schemas/Photo");
    let photo = &document.value()["components"]["schemas"]["Photo"];
    assert_eq!(photo["properties"]["file"]["format"], "binary");
    assert_eq!(statuses(photos), "200 400 408 413 415 default");
    let me = &paths["/me"]["get"];
    assert_eq!(me["security"][0]["bearer"], serde_json::json!([]));
    assert!(me["responses"]["401"]["headers"]["www-authenticate"].is_object());
    assert_eq!(statuses(me), "200 401 503");
    let name = &paths["/name"];
    assert_eq!(statuses(&name["get"]), "200 304");
    assert!(name["get"]["responses"]["200"]["headers"]["etag"].is_object());
    assert_eq!(
        statuses(&name["put"]),
        "204 400 408 412 413 415 428 default"
    );
    assert_eq!(name["put"]["parameters"][0]["required"], true);
    assert_eq!(statuses(&paths["/talk"]["get"]), "101 403 426");
}

#[tokio::test]
async fn forms_states_and_tokens() {
    let at = routes().with_state(Arc::new(App {
        name: Mutex::default(),
        tokens: Tokens::new("ann", "us", async || Err("there is nobody".into())),
    }));
    let ask = async |what: &str, headers: &[(&str, &str)], body: String| {
        let (method, path) = what.split_once(' ').unwrap();
        let mut request = http::Request::builder().method(method).uri(path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let mut answer = at.ask(request.body(Body::from(body)).unwrap()).await;
        let read = answer.body_mut().read(10_000).await.unwrap();
        (answer, String::from_utf8(read.to_vec()).unwrap())
    };
    let form = |size| {
        let file = "x".repeat(size);
        let part = "content-disposition: form-data; name=";
        format!("--b\r\n{part}\"title\"\r\n\r\nsea\r\n--b\r\n{part}\"file\"\r\n\r\n{file}\r\n--b--")
    };
    let kind = ("content-type", "multipart/form-data; boundary=b");
    let (answer, said) = ask("POST /photos", &[kind], form(5)).await;
    assert_eq!(
        (answer.status().as_u16(), &*said),
        (200, r#"{"bytes":[3,5]}"#)
    );
    assert_eq!(
        ask("POST /photos", &[kind], form(2000)).await.0.status(),
        413
    );
    assert_eq!(ask("POST /photos", &[], form(5)).await.0.status(), 415);
    let (answer, _) = ask("GET /me", &[], String::new()).await;
    assert_eq!(
        (
            answer.status().as_u16(),
            &answer.headers()["www-authenticate"]
        ),
        (401, &"Bearer".parse().unwrap())
    );

    let json = ("content-type", "application/json");
    let (answer, _) = ask("GET /name", &[], String::new()).await;
    assert_eq!(answer.status(), 200);
    let tag = answer.headers()["etag"].to_str().unwrap().to_owned();
    let new = || "\"new\"".to_owned();
    assert_eq!(ask("PUT /name", &[json], new()).await.0.status(), 428);
    for status in [204, 412] {
        let (answer, _) = ask("PUT /name", &[json, ("if-match", &tag)], new()).await;
        assert_eq!(answer.status(), status);
    }
    assert_eq!(
        ask("GET /name", &[("if-none-match", "\"new\"")], String::new())
            .await
            .0
            .status(),
        304
    );
}
