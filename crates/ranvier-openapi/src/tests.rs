use crate::*;
use ranvier_http::{
    Answer, Created, FromRequest, Header, Json, NoContent, Page, PageQuery, Path, Problem, Query,
    Request, Response, Route, Routes, SecurityScheme, Sse, Status, Untyped, http,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

fn build(routes: &Routes<()>) -> Value {
    let document = OpenApi::new("Things", "1").document(&routes.contracts());
    let document = document.unwrap().0;
    walk(&document, &document);
    document
}

/// Every reference has a target.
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

fn wrong(routes: &Routes<()>) -> Vec<String> {
    let document = OpenApi::new("Things", "1").document(&routes.contracts());
    document.map_or_else(|error| error.0, |_| Vec::new())
}

fn names(document: &Value) -> Vec<&str> {
    let schemas = document["components"]["schemas"].as_object();
    schemas
        .into_iter()
        .flatten()
        .map(|(name, _)| &**name)
        .collect()
}

mod other {
    #[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
    pub(super) struct Item {
        pub(super) code: String,
    }
    #[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
    pub(super) struct Wrapped {
        pub(super) inner: Item,
    }
}

mod wrapped {
    #[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
    pub(super) struct Item {
        pub(super) inner: super::Item,
    }
}

#[derive(Serialize, Deserialize, JsonSchema)]
struct Item {
    /// Its number.
    id: u32,
    #[serde(default)]
    notes: Vec<String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
struct Order {
    item: Item,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Color {
    Red,
    Blue,
}

/// Something is asked for with a header.
struct Version;
impl<S: Send + Sync> FromRequest<S> for Version {
    fn describe(contract: &mut Contract) {
        let name = |name| http::HeaderName::from_static(name);
        let header = Header::new(name("x-version"), "Which one is meant.");
        contract.headers.push(header.required());
        contract
            .headers
            .push(Header::new(name("accept"), "Not here."));
        let left = Header::new(name("x-left"), "How many there are.");
        let answer = Answer::new(204, "It is gone").header(left);
        contract.answers(answer);
    }
    async fn from_request(_: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        Ok(Self)
    }
}

#[test]
fn oas_001_what_a_route_says() {
    #[derive(Deserialize, JsonSchema)]
    #[expect(dead_code)]
    struct Search {
        /// Only these.
        color: Option<Color>,
    }
    async fn change(
        _: Path<(u32, String)>,
        _: Query<Search>,
        _: Version,
        item: Json<Item>,
    ) -> Result<Json<Item>, Problem> {
        Ok(item)
    }
    let route = Route::new("/items/{id}/{*rest}")
        .id("change")
        .summary("Changes it")
        .description("*All* of it")
        .tag("a")
        .tag("b")
        .deprecated();
    let routes = Routes::<()>::new()
        .put(route, change)
        .get("/", async || "hello")
        .get(Route::new("/metrics").internal(), async || "1")
        .service(
            "/raw",
            Routes::new().get("/", async || "").with_state(Arc::new(())),
        );
    let document = OpenApi::new("Things", "7").description("All");
    let document = document.document(&routes.contracts()).unwrap();
    let document = document.value();
    assert_eq!(document["openapi"], "3.1.0");
    let info = json!({"title": "Things", "version": "7", "description": "All"});
    assert_eq!(document["info"], info);
    let paths: Vec<_> = document["paths"].as_object().unwrap().keys().collect();
    assert_eq!(paths, ["/", "/items/{id}/{rest}"]);
    assert_eq!(
        document["paths"]["/"]["get"],
        json!({
            "operationId": "get",
            "responses": {"200": {"description": "a text", "content": {"text/plain": {}}}},
        })
    );
    let mut change = document["paths"]["/items/{id}/{rest}"]["put"].clone();
    let answers = change["responses"].take();
    let number = json!({"type": "integer", "format": "uint32", "minimum": 0});
    let color = json!({"$ref": "#/components/schemas/Color"});
    let input = json!({"$ref": "#/components/schemas/ItemInput"});
    assert_eq!(
        change,
        json!({
            "operationId": "change",
            "summary": "Changes it",
            "description": "*All* of it",
            "tags": ["a", "b"],
            "deprecated": true,
            "parameters": [
                {"name": "id", "in": "path", "required": true, "schema": number},
                {"name": "rest", "in": "path", "required": true, "schema": {"type": "string"}},
                {"name": "color", "in": "query", "required": false, "schema": color,
                    "description": "Only these."},
                {"name": "x-version", "in": "header", "required": true,
                    "schema": {"type": "string"}, "description": "Which one is meant."},
            ],
            "requestBody": {
                "required": true,
                "content": {"application/json": {"schema": input}},
            },
            "responses": null,
        })
    );
    let all: Vec<_> = answers.as_object().unwrap().keys().collect();
    assert_eq!(all, ["200", "204", "400", "408", "413", "415", "default"]);
    let schema = |status: &str, kind: &str| &answers[status]["content"][kind]["schema"]["$ref"];
    let problem = "#/components/schemas/Problem";
    assert_eq!(
        schema("200", "application/json"),
        "#/components/schemas/Item"
    );
    assert_eq!(schema("400", "application/problem+json"), problem);
    assert_eq!(schema("default", "application/problem+json"), problem);
    assert_eq!(
        answers["204"],
        json!({
            "description": "It is gone",
            "headers": {"x-left": {"description": "How many there are.", "required": false,
                "schema": {"type": "string"}}},
        })
    );
}

#[test]
fn oas_001_an_answer_with_several_types() {
    type Both = Result<Json<Item>, Status<200, Json<Color>>>;
    let routes = Routes::new()
        .get("/", async || -> Both { Err(Status(Json(Color::Red))) })
        .get("/any", async || -> Result<Json<Item>, Untyped<Item>> {
            Err(Untyped(Item {
                id: 1,
                notes: vec![],
            }))
        });
    let document = build(&routes);
    let schema = |path: &str| {
        let answer = &document["paths"][path]["get"]["responses"]["200"];
        answer["content"]["application/json"].clone()
    };
    let schemas = ["Item", "Color"].map(|it| json!({"$ref": format!("#/components/schemas/{it}")}));
    assert_eq!(schema("/any"), json!({}), "one of them can be anything");
    assert_eq!(schema("/"), json!({"schema": {"anyOf": schemas}}));
}

#[test]
fn oas_001_names_of_operations() {
    let routes = Routes::new()
        .get("/users/{user_id}/orders", async || NoContent)
        .post("/a-b/c.json", async || NoContent)
        .get("/files/{*path}", async || NoContent)
        .get("/pages/{name}.html", async || NoContent);
    let document = build(&routes);
    let id = |path: &str, method: &str| document["paths"][path][method]["operationId"].clone();
    assert_eq!(
        id("/users/{user_id}/orders", "get"),
        "getUsersByUserIdOrders"
    );
    assert_eq!(id("/a-b/c.json", "post"), "postABCJson");
    assert_eq!(id("/files/{path}", "get"), "getFilesByPath");
    assert_eq!(id("/pages/{name}.html", "get"), "getPagesByNameHtml");
    assert!(document.get("components").is_none());
}

#[test]
fn oas_006_who_asks() {
    struct Signed<const N: usize>;
    impl<const N: usize> FromRequest<()> for Signed<N> {
        fn describe(contract: &mut Contract) {
            contract.needs(match N {
                0 => vec![SecurityScheme::bearer(), SecurityScheme::cookie("session")],
                1 => vec![SecurityScheme::header("x-key")],
                _ => vec![SecurityScheme::header("session")],
            });
        }
        async fn from_request(_: &mut Request, _: &Arc<()>) -> Result<Self, Response> {
            Ok(Self)
        }
    }
    async fn who(_: Signed<0>) -> NoContent {
        NoContent
    }
    let routes = Routes::new()
        .get("/one", who)
        .nest("/two", Routes::new().get("/", who).require::<Signed<1>>())
        .require::<Signed<0>>()
        .nest("/", Routes::new());
    let document = build(&routes);
    let security = |path: &str| document["paths"][path]["get"]["security"].clone();
    assert_eq!(security("/one"), json!([{"bearer": []}, {"session": []}]));
    let both = json!([{"bearer": [], "x-key": []}, {"session": [], "x-key": []}]);
    assert_eq!(security("/two"), both);
    assert!(document["paths"]["/one"]["get"]["responses"]["401"].is_object());
    assert_eq!(
        document["components"]["securitySchemes"],
        json!({
            "bearer": {"type": "http", "scheme": "bearer"},
            "session": {"type": "apiKey", "in": "cookie", "name": "session"},
            "x-key": {"type": "apiKey", "in": "header", "name": "x-key"},
        })
    );
    let twice = Routes::new().get("/", async |_: Signed<0>, _: Signed<2>| NoContent);
    assert_eq!(
        wrong(&twice),
        ["different security schemes are named \"session\""]
    );
    let open = Routes::new().get("/", async || NoContent);
    assert!(build(&open)["paths"]["/"]["get"].get("security").is_none());
}

#[test]
fn oas_002_what_cannot_be_described() {
    async fn unknown() -> Response {
        Response::new("".into())
    }
    let method = |name: &str| http::Method::from_bytes(name.as_bytes()).unwrap();
    let routes = Routes::new()
        .any("/any", async || NoContent)
        .on(method("PURGE"), "/purge", async || NoContent)
        .get("/{{x}}", async || NoContent)
        .get("/unknown", unknown)
        .get("/fails", async || -> Result<Response, Problem> {
            Ok(unknown().await)
        })
        .get(
            Route::new("/known").answers(Answer::new(302, "elsewhere")),
            unknown,
        )
        .get(Route::new("/x").id("same"), async || NoContent)
        .get(Route::new("/y").id("same"), async || NoContent);
    let says = "the type does not say what is answered if it works: Route::answers does";
    assert_eq!(
        wrong(&routes),
        [
            "any method of /any cannot be described: it has to be internal()".to_owned(),
            "PURGE of /purge cannot be described: it has to be internal()".to_owned(),
            "GET /{{x}}: a brace in a path cannot be described".to_owned(),
            format!("GET /unknown: {says}"),
            format!("GET /fails: {says}"),
            "GET /x and GET /y have the same id \"same\": set Route::id".to_owned(),
        ]
    );
    // Those of two applications in one document.
    let one = Routes::<()>::new().get("/a/{id}", async || NoContent);
    let two = Routes::<()>::new()
        .get("/a/{id}", async || NoContent)
        .put("/a/{name}/b", async || NoContent);
    let three = Routes::<()>::new().put("/a/{id}/b", async || NoContent);
    let all = [one.contracts(), two.contracts(), three.contracts()].concat();
    let error = OpenApi::new("", "").document(&all).unwrap_err();
    assert_eq!(
        error.to_string(),
        "there is no document: GET /a/{id} is there twice; /a/{name}/b and /a/{id}/b are the \
         same path"
    );
}

#[test]
fn oas_003_types_of_the_same_name() {
    let of = |two: fn(Route, Routes<()>) -> Routes<()>| {
        two(
            Route::new("/b"),
            Routes::new().get("/a", async |_: Json<Order>| NoContent),
        )
    };
    let conflict = "different types are named \"Item\": name one of them with #[schemars(rename \
                    = \"…\")], and a generic one with \"{T}Item\"";
    let nested = of(|route, routes| routes.put(route, async |_: Json<other::Wrapped>| NoContent));
    assert_eq!(wrong(&nested), [conflict]);
    let direct = of(|route, routes| routes.put(route, async |_: Json<other::Item>| NoContent));
    assert_eq!(wrong(&direct), [conflict]);
    let holds = of(|route, routes| routes.put(route, async |_: Json<wrapped::Item>| NoContent));
    assert_eq!(wrong(&holds), [conflict]);
    let alone = Routes::new().put("/", async |_: Json<wrapped::Item>| NoContent);
    assert_eq!(wrong(&alone), [conflict]);
    let same = of(|route, routes| routes.put(route, async |_: Json<Item>| NoContent));
    assert_eq!(names(&build(&same)), ["Item", "Order", "Problem"]);
}

#[test]
fn oas_003_what_is_read_and_what_is_written() {
    async fn change(item: Json<Order>) -> Created<Order> {
        Created::new(item.0)
    }
    async fn list(_: PageQuery) -> Page<Item> {
        Page {
            items: vec![],
            next: None,
        }
    }
    async fn colors(_: PageQuery) -> Page<Color> {
        Page {
            items: vec![],
            next: None,
        }
    }
    let routes = Routes::new()
        .post("/", change)
        .get("/", list)
        .get("/colors", colors);
    let document = build(&routes);
    assert_eq!(
        names(&document),
        [
            "Color",
            "ColorPage",
            "Item",
            "ItemInput",
            "ItemPage",
            "Order",
            "OrderInput",
            "Problem"
        ]
    );
    let schemas = &document["components"]["schemas"];
    assert_eq!(schemas["Item"]["required"], json!(["id", "notes"]));
    assert_eq!(schemas["ItemInput"]["required"], json!(["id"]));
    let inside = |name: &str| &schemas[name]["properties"]["item"]["$ref"];
    assert_eq!(inside("OrderInput"), "#/components/schemas/ItemInput");
    assert_eq!(inside("Order"), "#/components/schemas/Item");
}

#[test]
fn oas_003_types_that_hold_each_other() {
    #[derive(Serialize, JsonSchema)]
    struct Folder {
        files: Vec<File>,
    }
    #[derive(Serialize, JsonSchema)]
    struct File {
        parent: Option<Box<Folder>>,
    }
    let routes = Routes::new()
        .get("/folder", async || Json(Folder { files: vec![] }))
        .get("/file", async || Json(File { parent: None }))
        .get("/files", async || Json(vec![File { parent: None }]));
    let document = build(&routes);
    assert_eq!(names(&document), ["File", "Folder"]);
    let schemas = &document["components"]["schemas"];
    let files = &schemas["Folder"]["properties"]["files"]["items"];
    assert_eq!(files["$ref"], "#/components/schemas/File");
    let parent = &schemas["File"]["properties"]["parent"]["anyOf"][0];
    assert_eq!(parent["$ref"], "#/components/schemas/Folder");
}

#[test]
fn oas_004_parameters() {
    #[derive(Deserialize, JsonSchema)]
    #[expect(dead_code)]
    struct Shade {
        color: Color,
        number: Option<u8>,
    }
    #[derive(Deserialize, JsonSchema)]
    #[expect(dead_code)]
    struct Search {
        #[serde(default)]
        color: Vec<Color>,
        #[serde(default)]
        after: Option<u8>,
        name: String,
        #[serde(default)]
        few: bool,
    }
    let routes = Routes::new()
        .get("/{number}/{color}", async |_: Path<Shade>| NoContent)
        .get("/one/{color}", async |_: Path<Color>| NoContent)
        .get("/map/{a}/{b}", async |_: Path<HashMap<String, String>>| {
            NoContent
        })
        .get(
            "/list",
            async |_: PageQuery, _: Query<Search>, _: Query<()>| NoContent,
        );
    let document = build(&routes);
    let parameters = |path: &str| {
        let list = document["paths"][path]["get"]["parameters"]
            .as_array()
            .unwrap();
        let list = list.iter().map(|it| {
            let schema = &it["schema"];
            let kind = schema["type"].as_str().or(schema["$ref"].as_str()).unwrap();
            let name = it["name"].as_str().unwrap();
            let kind = kind.rsplit('/').next().unwrap();
            format!(
                "{name}:{kind}{}",
                if it["required"] == true { "!" } else { "" }
            )
        });
        list.collect::<Vec<_>>().join(" ")
    };
    assert_eq!(
        parameters("/{number}/{color}"),
        "number:integer! color:Color!"
    );
    assert_eq!(parameters("/one/{color}"), "color:Color!");
    assert_eq!(parameters("/map/{a}/{b}"), "a:string! b:string!");
    let list = "after:string color:array few:boolean limit:integer name:string!";
    assert_eq!(
        parameters("/list"),
        list,
        "the first that is read says what it is"
    );
    assert!(!document["paths"].to_string().contains("null"));
    #[derive(Deserialize, JsonSchema)]
    #[expect(dead_code)]
    struct Lists {
        lists: Vec<Vec<u8>>,
    }

    let routes = Routes::new()
        .get("/{x}", async |_: Path<HashMap<String, String>>| NoContent)
        .get("/b", async |_: Query<Order>| NoContent)
        .get("/c", async |_: Query<HashMap<String, String>>| NoContent)
        .get("/d", async |_: Query<HashMap<String, Item>>| NoContent)
        .get("/e", async |_: Query<Lists>| NoContent);
    assert_eq!(
        wrong(&routes),
        [
            "GET /b: the query cannot be described: \"item\" is neither a value nor a list of values",
            "GET /c: the query cannot be described: a type in it does not say the names",
            "GET /d: the query cannot be described: a type in it does not say the names",
            "GET /e: the query cannot be described: \"lists\" is neither a value nor a list of values",
        ]
    );
}

#[test]
fn oas_005_a_file_that_is_old() {
    let file = std::env::temp_dir().join(format!("ranvier-openapi-{}.json", std::process::id()));
    let document = |path: &str| {
        let routes = Routes::<()>::new().get(path, async || NoContent);
        OpenApi::new("", "").document(&routes.contracts()).unwrap()
    };
    let old = document("/old/x");
    old.write_file(&file).unwrap();
    old.check_file(&file).unwrap();
    // Git may change the ends of the lines.
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.ends_with("}\n"));
    std::fs::write(&file, text.replace('\n', "\r\n")).unwrap();
    let current = old.check_file(&file);
    let outdated = document("/new").check_file(&file);
    std::fs::write(&file, "{").unwrap();
    let broken = old.check_file(&file);
    std::fs::remove_file(&file).unwrap();
    current.unwrap();
    let Err(FileError::Outdated(_, places)) = outdated else {
        panic!("the file is old");
    };
    assert_eq!(places, ["/paths/~1old~1x", "/paths/~1new"]);
    assert!(matches!(broken, Err(FileError::NotJson(..))));
    assert!(matches!(old.check_file(&file), Err(FileError::Io(..))));

    let mut many = Vec::new();
    let of = |value: u8| (0..20).map(|n| (n.to_string(), json!(value))).collect();
    document::differences(&Value::Object(of(1)), &Value::Object(of(2)), "", &mut many);
    assert_eq!(many.len(), 10);
}

#[test]
fn oas_007_events() {
    #[derive(Serialize, JsonSchema)]
    struct News {
        text: String,
    }
    async fn news() -> Sse<News> {
        Sse::new(async |_| {})
    }
    let document = build(&Routes::new().get("/", news));
    let answer = &document["paths"]["/"]["get"]["responses"]["200"];
    assert_eq!(
        answer["content"]["text/event-stream"],
        json!({
            "schema": {"type": "string"},
            "x-item-schema": {"$ref": "#/components/schemas/News"},
        })
    );
    let news = &document["components"]["schemas"]["News"];
    assert_eq!(news["properties"]["text"]["type"], "string");
}
