//! The example API: its document is current, and its routes do what it says.

#[path = "../examples/users_api.rs"]
mod users_api;

use http::StatusCode;
use ranvier_http::{TestApp, TestRequest, TestResponse};
use serde_json::{Value, json};
use users_api::{api, document};

const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/examples/users_api.openapi.json"
);

#[test]
fn the_file_is_current() {
    let document = document().unwrap();
    if std::env::var_os("UPDATE_OPENAPI").is_some() {
        document.write_file(FILE).unwrap();
    }
    document.check_file(FILE).unwrap();
}

#[test]
fn every_reference_has_a_target() {
    fn walk(value: &Value, document: &Value) {
        match value {
            Value::Object(object) => {
                assert!(!object.contains_key("$defs") && !object.contains_key("$schema"));
                if let Some(Value::String(reference)) = object.get("$ref") {
                    let target = document.pointer(reference.trim_start_matches('#'));
                    assert!(target.is_some(), "{reference}");
                }
                object.values().for_each(|value| walk(value, document));
            }
            Value::Array(items) => items.iter().for_each(|value| walk(value, document)),
            _ => {}
        }
    }
    let document = document().unwrap().into_value();
    walk(&document, &document);
}

#[test]
fn types_are_named_once_and_split_only_where_requests_differ() {
    let document = document().unwrap().into_value();
    let schemas = document["components"]["schemas"].as_object().unwrap();
    let names: Vec<&str> = schemas.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "Address",
            "AddressInput",
            "CreateUser",
            "Department",
            "ErrorBody",
            "Event",
            "Role",
            "User",
            "UserInput",
            "UserPage"
        ]
    );
    // `roles` has a serde default: a request may leave it out, a response always
    // has it.
    let required = |name: &str| {
        let fields = schemas[name]["required"].as_array().unwrap();
        fields.contains(&json!("roles"))
    };
    assert!(required("User") && !required("UserInput"));
    assert_eq!(
        document
            .pointer("/paths/~1api~1users~1{id}/put/requestBody/content/application~1json/schema"),
        Some(&json!({ "$ref": "#/components/schemas/UserInput" }))
    );
    assert_eq!(
        schemas["Department"]["properties"]["children"]["items"],
        json!({ "$ref": "#/components/schemas/Department" })
    );
}

#[test]
fn health_endpoints_are_not_part_of_the_contract() {
    let document = document().unwrap().into_value();
    assert!(document["paths"].get("/healthz").is_none());
}

async fn get(path: &str) -> TestResponse {
    let request = TestRequest::get(path).header("authorization", "Bearer example-token");
    TestApp::new(api(), ()).send(request).await.unwrap()
}

#[tokio::test]
async fn the_routes_decode_the_declared_query() {
    let page: Value = get("/api/users?id=1&id=3&role=member&limit=1")
        .await
        .json()
        .unwrap();
    assert_eq!(page["total"], 2);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);

    for wrong in ["/api/users?limit=many", "/api/users?role=owner"] {
        let response = get(wrong).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{wrong}");
        let body: Value = response.json().unwrap();
        assert!(body["error"].is_string());
    }
}

#[tokio::test]
async fn the_routes_decode_the_declared_path() {
    let user: Value = get("/api/users/7").await.json().unwrap();
    assert_eq!(user["id"], 7);
    assert_eq!(
        get("/api/users/seven").await.status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn a_guard_rejects_before_an_input_is_decoded() {
    let request = TestRequest::get("/api/users?limit=many");
    let response = TestApp::new(api(), ()).send(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}
