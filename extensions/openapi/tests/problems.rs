//! What cannot be described correctly is an error.

use ranvier_core::prelude::*;
use ranvier_http::{ContentContract, prelude::*};
use ranvier_openapi::{DocumentFileError, OpenApiGenerator, OpenApiProblem, SecurityScheme};
use ranvier_runtime::Axon;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone)]
struct Pong;

#[async_trait::async_trait]
impl Transition<(), String> for Pong {
    type Error = String;
    type Resources = ();
    async fn run(&self, _: (), _: &(), _: &mut Bus) -> Outcome<String, String> {
        Outcome::next("pong".into())
    }
}

fn pong() -> Axon<(), String, String> {
    Axon::simple::<String>("ping").then(Pong)
}

fn problems(ingress: &HttpIngress<()>) -> Vec<OpenApiProblem> {
    match OpenApiGenerator::from_ingress(ingress).build() {
        Ok(_) => Vec::new(),
        Err(error) => error.problems,
    }
}

fn build(ingress: &HttpIngress<()>) -> Value {
    let document = OpenApiGenerator::from_ingress(ingress).build();
    document.unwrap().into_value()
}

mod other {
    #[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
    pub struct Item {
        pub code: String,
    }
}

#[derive(Serialize, Deserialize, JsonSchema)]
struct Item {
    id: u32,
}

#[derive(Serialize, Deserialize, JsonSchema)]
struct Order {
    item: Item,
}

#[test]
fn different_types_of_one_name() {
    let with = |a: RouteSpec, b: RouteSpec| Ranvier::http::<()>().get(a, pong()).get(b, pong());
    let ok = http::StatusCode::OK;
    let conflict = with(
        RouteSpec::new("/a").responds::<Order>(ok, "nested"),
        RouteSpec::new("/b").responds::<other::Item>(ok, "direct"),
    );
    assert_eq!(
        problems(&conflict),
        [OpenApiProblem::TypeNameConflict {
            name: "Item".into()
        }]
    );
    let same = with(
        RouteSpec::new("/a").responds::<Order>(ok, "nested"),
        RouteSpec::new("/b").responds::<Item>(ok, "direct"),
    );
    assert_eq!(problems(&same), []);
}

#[test]
fn routes_a_client_cannot_tell_apart() {
    let ingress = Ranvier::http::<()>()
        .get("/users/:id", pong())
        .get("/users/:id", pong())
        .delete("/users/:name", pong())
        .get(RouteSpec::new("/x").id("same"), pong())
        .get(RouteSpec::new("/y").id("same"), pong());
    assert_eq!(
        problems(&ingress),
        [
            OpenApiProblem::DuplicateOperationId {
                id: "getUsersById".into()
            },
            OpenApiProblem::DuplicateOperationId { id: "same".into() },
            OpenApiProblem::DuplicateOperation {
                operation: "GET /users/:id".into()
            },
            OpenApiProblem::AmbiguousPaths {
                first: "/users/{id}".into(),
                second: "/users/{name}".into()
            },
        ]
    );
}

#[test]
fn parameter_types_that_do_not_fit() {
    let ingress = Ranvier::http::<()>()
        .get(RouteSpec::new("/a/:other").path_params::<Item>(), pong())
        .get(RouteSpec::new("/b").query::<Order>(), pong())
        .get(RouteSpec::new("/c").query::<Vec<String>>(), pong());
    assert_eq!(
        problems(&ingress),
        [
            OpenApiProblem::PathMismatch {
                operation: "GET /a/:other".into()
            },
            OpenApiProblem::UnsupportedParameter {
                operation: "GET /b".into(),
                field: Some("item".into())
            },
            OpenApiProblem::UnsupportedParameter {
                operation: "GET /c".into(),
                field: None
            },
        ]
    );
}

/// The names `AuthGuard` puts on real routes match the schemes here.
#[test]
fn security_comes_from_the_guards_and_has_to_be_defined() {
    use ranvier_core::iam::IamIdentity;
    let guard = || AuthGuard::<()>::custom(|_| Ok(IamIdentity::new("user")));
    let ingress = Ranvier::http::<()>()
        .get_with_guards(
            "/header",
            pong(),
            ranvier_http::guards![AuthGuard::<()>::bearer(vec!["token".into()])],
        )
        .get_with_guards(
            "/cookie",
            pong(),
            ranvier_http::guards![guard().from_cookie("ACCESS")],
        )
        .get_with_guards(
            "/key",
            pong(),
            ranvier_http::guards![guard().with_security_scheme("deviceKey")],
        )
        .get("/public", pong());
    let undefined = |name: &str| OpenApiProblem::UndefinedSecurityScheme { name: name.into() };
    assert_eq!(
        problems(&ingress),
        [
            undefined("bearerAuth"),
            undefined("cookieAuth"),
            undefined("deviceKey")
        ]
    );

    let document = OpenApiGenerator::from_ingress(&ingress)
        .with_bearer_auth()
        .with_cookie_auth("ACCESS")
        .with_security_scheme("deviceKey", SecurityScheme::header("x-device-key"))
        .build()
        .unwrap()
        .into_value();
    for (path, scheme) in [
        ("/header", "bearerAuth"),
        ("/cookie", "cookieAuth"),
        ("/key", "deviceKey"),
    ] {
        assert_eq!(
            document["paths"][path]["get"]["security"],
            json!([{ scheme: [] }]),
            "{path}"
        );
    }
    assert!(
        document["paths"]["/public"]["get"]
            .get("security")
            .is_none()
    );
    assert_eq!(
        document["components"]["securitySchemes"]["cookieAuth"],
        json!({ "type": "apiKey", "in": "cookie", "name": "ACCESS" })
    );
}

#[test]
fn a_spec_describes_what_the_route_does_not_know() {
    let ingress = Ranvier::http::<()>()
        .get(
            RouteSpec::new("/files/*path")
                .description("Any file.")
                .deprecated()
                .response(
                    http::StatusCode::OK,
                    "The file",
                    Some(ContentContract::new("application/octet-stream", None)),
                )
                .responds::<ErrorBody>(http::StatusCode::NOT_FOUND, "No such file"),
            pong(),
        )
        .get(RouteSpec::new("/metrics").internal(), pong());
    let document = build(&ingress);
    assert_eq!(document["paths"].as_object().unwrap().len(), 1);
    assert_eq!(
        document["paths"]["/files/{path}"]["get"],
        json!({
            "operationId": "getFilesByPath",
            "description": "Any file.",
            "deprecated": true,
            "parameters": [
                { "name": "path", "in": "path", "required": true, "schema": { "type": "string" } }
            ],
            "responses": {
                "200": {
                    "description": "The file",
                    "content": { "application/octet-stream": {} }
                },
                "404": {
                    "description": "No such file",
                    "content": { "application/json": {
                        "schema": { "$ref": "#/components/schemas/ErrorBody" }
                    } }
                }
            }
        })
    );
}

#[test]
fn a_declared_type_does_not_replace_the_real_one() {
    let spec = RouteSpec::new("/ping").responds::<Item>(http::StatusCode::OK, "The answer");
    let document = build(&Ranvier::http::<()>().get_json_out(spec, pong()));
    let response = &document["paths"]["/ping"]["get"]["responses"]["200"];
    assert_eq!(response["description"], "The answer");
    let schema = &response["content"]["application/json"]["schema"];
    assert_eq!(schema["type"], "string");
}

#[test]
fn an_outdated_file_names_the_place() {
    let file = std::env::temp_dir().join(format!("ranvier-openapi-{}.json", std::process::id()));
    let document = |path: &str| {
        let ingress = Ranvier::http::<()>().get(path, pong());
        OpenApiGenerator::from_ingress(&ingress).build().unwrap()
    };
    let old = document("/old");
    // Line ends do not matter: git may change them.
    std::fs::write(&file, old.to_json().replace('\n', "\r\n")).unwrap();
    let current = old.check_file(&file);
    let outdated = document("/new").check_file(&file);
    std::fs::remove_file(&file).unwrap();
    current.unwrap();
    let Err(DocumentFileError::Outdated(_, places)) = outdated else {
        panic!("the file is outdated");
    };
    assert_eq!(places, ["/paths/~1old", "/paths/~1new"]);
    assert!(matches!(
        old.check_file(&file),
        Err(DocumentFileError::Io(..))
    ));
}

#[derive(Serialize, Deserialize, JsonSchema)]
struct Folder {
    files: Vec<File>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
struct File {
    parent: Option<Box<Folder>>,
}

#[test]
fn types_that_refer_to_each_other_are_the_same_from_either_side() {
    let ok = http::StatusCode::OK;
    let ingress = Ranvier::http::<()>()
        .get(RouteSpec::new("/folder").responds::<Folder>(ok, ""), pong())
        .get(RouteSpec::new("/file").responds::<File>(ok, ""), pong())
        .get(
            RouteSpec::new("/files").responds::<Vec<File>>(ok, ""),
            pong(),
        );
    let document = build(&ingress);
    let schemas = document["components"]["schemas"].as_object().unwrap();
    assert_eq!(schemas.keys().collect::<Vec<_>>(), ["File", "Folder"]);
    assert_eq!(
        schemas["Folder"]["properties"]["files"]["items"],
        json!({ "$ref": "#/components/schemas/File" })
    );
    assert_eq!(
        schemas["File"]["properties"]["parent"]["anyOf"][0],
        json!({ "$ref": "#/components/schemas/Folder" })
    );
}

mod wrapped {
    #[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
    pub struct Item {
        pub inner: super::Item,
    }
}

#[test]
fn a_type_that_holds_another_of_its_name() {
    let spec = RouteSpec::new("/a").responds::<wrapped::Item>(http::StatusCode::OK, "");
    assert_eq!(
        problems(&Ranvier::http::<()>().get(spec, pong())),
        [OpenApiProblem::TypeNameConflict {
            name: "Item".into()
        }]
    );
}
