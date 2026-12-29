//! What is read, what is answered, and what the contract says of it.

use super::*;
use std::collections::{BTreeMap, HashMap};

fn send<T: Send + Sync>() {}

#[derive(Debug, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Color {
    Red,
    Blue,
}

#[derive(Debug, Deserialize, JsonSchema, PartialEq)]
struct Search {
    text: Option<String>,
    #[serde(default)]
    color: Vec<Color>,
    page: Option<u8>,
    #[serde(default)]
    exact: bool,
    factor: Option<f64>,
}

async fn search(Query(search): Query<Search>) -> String {
    format!("{search:?}")
}

#[tokio::test]
async fn htt_009_what_is_in_a_query() {
    let endpoint = Endpoint::from(Routes::new().get("/", search));
    let all = "text=a%20b%26+c&color=red&exact=true&other=1&color=blue&page=3&other=2&factor=-1.5";
    let expected = r#"Search { text: Some("a b& c"), color: [Red, Blue], page: Some(3), exact: true, factor: Some(-1.5) }"#;
    assert_eq!(text(&endpoint, "GET", &format!("/?{all}")).await, expected);
    let nothing = "Search { text: None, color: [], page: None, exact: false, factor: None }";
    for query in ["/", "/?", "/?text=&page=&factor="] {
        assert_eq!(text(&endpoint, "GET", query).await, nothing, "{query}");
    }
    for (query, why) in [
        (
            "page=256",
            "page: it is not a whole number from 0 on, or it is too large",
        ),
        ("page=1&page=2", "page: it is there more than once"),
        ("exact=yes", "exact: it is not true or false"),
        ("factor=inf", "factor: it is not a number"),
        (
            "color=green",
            "color: unknown variant `green`, expected `red` or `blue`",
        ),
    ] {
        let answer = text(&endpoint, "GET", &format!("/?{query}")).await;
        assert!(answer.contains("\"status\":400"), "{answer}");
        assert!(answer.contains(why), "{answer}");
    }
}

#[tokio::test]
async fn htt_009_a_query_with_many_names() {
    async fn count(Query(all): Query<BTreeMap<String, Vec<String>>>) -> String {
        format!(
            "{} {}",
            all.len(),
            all.values().map(Vec::len).sum::<usize>()
        )
    }
    async fn none(Query(()): Query<()>) -> NoContent {
        NoContent
    }
    let endpoint = Endpoint::from(Routes::new().get("/", count).get("/none", none));
    let same = "a&".repeat(10_000);
    let other: String = (0..5_000).map(|number| format!("b{number}&")).collect();
    let since = Instant::now();
    let answer = text(&endpoint, "GET", &format!("/?{same}{other}")).await;
    assert_eq!(answer, "5001 15000");
    assert!(
        since.elapsed() < Duration::from_secs(1),
        "{:?}",
        since.elapsed()
    );
    assert_eq!(answer_of(&endpoint, "/none?a=1").await, 204);
}

async fn answer_of(endpoint: &Endpoint, path: &str) -> u16 {
    answer(endpoint, "GET", path).await.status().as_u16()
}

#[derive(Debug, Deserialize, JsonSchema)]
#[allow(dead_code)] // Only `Debug` reads them.
struct Place {
    color: Color,
    number: i64,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[allow(dead_code)]
struct Id(u32);

#[tokio::test]
async fn htt_009_what_is_in_a_path() {
    let endpoint = Endpoint::from(
        Routes::new()
            .get("/named/{number}/{color}", async |Path(it): Path<Place>| {
                format!("{it:?}")
            })
            .get("/ordered/{a}/{b}", async |Path(it): Path<(Color, i64)>| {
                format!("{it:?}")
            })
            .get("/one/{id}", async |Path(it): Path<Id>| format!("{it:?}"))
            .get("/color/{id}", async |Path(it): Path<Color>| {
                format!("{it:?}")
            })
            .get("/text/{*rest}", async |Path(it): Path<String>| it)
            .get(
                "/map/{a}/{b}",
                async |Path(it): Path<BTreeMap<String, String>>| format!("{it:?}"),
            ),
    );
    for (path, expected) in [
        ("/named/-7/red", "Place { color: Red, number: -7 }"),
        ("/ordered/blue/8", "(Blue, 8)"),
        ("/one/9", "Id(9)"),
        ("/color/red", "Red"),
        ("/text/a/b%2Fc%20%C3%A9", "a/b/c é"),
        ("/map/1/2", r#"{"a": "1", "b": "2"}"#),
    ] {
        assert_eq!(text(&endpoint, "GET", path).await, expected);
    }
    for (path, why) in [
        ("/named/x/red", "number: it is not a whole number"),
        ("/ordered/red/x", "b: it is not a whole number"),
        ("/ordered/green/1", "a: unknown variant"),
        ("/one/-1", "id: it is not a whole number from 0 on"),
        ("/text/%FF", "the path is not UTF-8"),
    ] {
        let answer = text(&endpoint, "GET", path).await;
        assert!(
            answer.contains("\"status\":400") && answer.contains(why),
            "{answer}"
        );
    }
}

#[test]
fn htt_009_a_path_without_what_is_asked_for() {
    let get = |path: &str| Routes::<()>::new().get(path, async |_: Path<Place>| NoContent);
    assert_eq!(get("/{color}/{number}/{more}").contracts().len(), 1);
    let why = panics(|| get("/{color}").contracts());
    assert_eq!(why, r#"GET /{color} has no parameter "number""#);
    let two = Routes::<()>::new().get("/{a}", async |_: Path<(u8, u8)>| NoContent);
    let why = panics(|| two.contracts());
    assert_eq!(why, "GET /{a} has no parameter for each of 2 values");
    let one = Routes::<()>::new().get("/{{a}}", async |_: Path<u8>| NoContent);
    assert_eq!(
        panics(|| one.contracts()),
        "GET /{{a}} has no parameter at all"
    );
    for path in ["/{a}/{b}", "/{a}/{b}/{c}"] {
        let one = Routes::<()>::new().get(path, async |_: Path<u8>| NoContent);
        let why = format!("GET {path} has no parameter that is the only one");
        assert_eq!(panics(|| one.contracts()), why);
        let any = async |_: Path<HashMap<String, String>>| NoContent;
        assert_eq!(Routes::<()>::new().get(path, any).contracts().len(), 1);
    }
    let two = Routes::<()>::new().get("/{a}/{b}/{c}", async |_: Path<(u8, u8)>| NoContent);
    assert!(panics(|| two.contracts()).contains("2 values"));
    // The prefix may have it.
    let inner = Routes::<()>::new().get("/{number}", async |_: Path<Place>| NoContent);
    let outer = Routes::new().nest("/{color}", inner);
    assert_eq!(outer.contracts()[0].path, "/{color}/{number}");
}

#[test]
fn htt_009_a_query_has_names() {
    fn refused<T: serde::de::DeserializeOwned + JsonSchema + Send + 'static>() {
        let routes = Routes::<()>::new().get("/", async |_: Query<T>| NoContent);
        let why = "GET / reads a query without the names in it";
        assert_eq!(panics(|| routes.contracts()), why);
    }
    refused::<u32>();
    refused::<Vec<Point>>();
    refused::<(u8, u8)>();
    refused::<Option<Point>>();
    refused::<Option<u32>>();
    let known = Routes::<()>::new()
        .get("/a", async |_: Query<Point>| NoContent)
        .get("/b", async |_: Query<HashMap<String, String>>| NoContent)
        .get("/c", async |_: Query<serde_json::Value>| NoContent)
        .get("/d", async |_: Query<()>| NoContent);
    assert_eq!(known.contracts().len(), 4);
}

#[tokio::test]
async fn htt_016_what_a_handler_can_return() {
    fn headers() -> http::HeaderMap {
        [
            (http::header::CACHE_CONTROL, "no-store"),
            (http::header::CONTENT_TYPE, "a/b"),
        ]
        .map(|(name, value)| (name, value.parse().unwrap()))
        .into_iter()
        .collect()
    }
    let endpoint = Endpoint::from(
        Routes::new()
            .get("/created", async || Created::new(1).at("/things/1"))
            .get("/created-only", async || Created::new(1))
            .get("/badly", async || Created::new(1).at("/a\nb"))
            .get("/unwritable", async || {
                Created::new(HashMap::from([((1, 2), 3)])).at("/a")
            })
            .get("/nothing", async || NoContent)
            .get("/accepted", async || Status::<202, _>(Json(1)))
            .get("/not-accepted", async || {
                Status::<202, _>(Problem::new(409, "no"))
            })
            .get("/untyped", async || Untyped(serde_json::json!({"a": 1})))
            .post(
                "/untyped",
                async |Untyped(it): Untyped<serde_json::Value>| Untyped(it),
            )
            .get("/html", async || Html("<p>"))
            .get("/text", async || "text")
            .get("/other", async || Redirect::to("/text"))
            .get("/other-now", async || Redirect::temporary("/text"))
            .get("/other-always", async || Redirect::permanent("/text"))
            .get("/more", async || (headers(), "text"))
            .get("/problem", async || {
                Problem::new(409, "all gone")
                    .kind("/problems/sold-out")
                    .with("left", 0)
            }),
    );
    let json = "application/json";
    for (path, status, kind, location, body) in [
        ("/created", 201, json, "/things/1", "1"),
        ("/created-only", 201, json, "", "1"),
        ("/nothing", 204, "", "", ""),
        ("/accepted", 202, json, "", "1"),
        ("/untyped", 200, json, "", r#"{"a":1}"#),
        ("/html", 200, "text/html; charset=utf-8", "", "<p>"),
        ("/text", 200, "text/plain; charset=utf-8", "", "text"),
        ("/other", 303, "", "/text", ""),
        ("/other-now", 307, "", "/text", ""),
        ("/other-always", 308, "", "/text", ""),
        ("/more", 200, "a/b", "", "text"),
        (
            "/problem",
            409,
            "application/problem+json",
            "",
            r#"{"type":"/problems/sold-out","title":"Conflict","status":409,"detail":"all gone","left":0}"#,
        ),
    ] {
        let mut answer = answer(&endpoint, "GET", path).await;
        assert_eq!(answer.status(), status, "{path}");
        let header = |name: &str| {
            let value = answer.headers().get(name);
            value.map_or("", |value| value.to_str().unwrap()).to_owned()
        };
        assert_eq!(header("content-type"), kind, "{path}");
        assert_eq!(header("location"), location, "{path}");
        assert_eq!(answer.body_mut().read(1000).await.unwrap(), body, "{path}");
    }
    let request = http::Request::post("/untyped").header("content-type", json);
    let request = request.body(Body::from("[ 1 ]")).unwrap();
    let mut answer_to_it = endpoint.ask(request).await;
    assert_eq!(answer_to_it.body_mut().read(10).await.unwrap(), "[1]");
    assert_eq!(answer_of(&endpoint, "/badly").await, 500);
    assert_eq!(answer_of(&endpoint, "/not-accepted").await, 409);
    let more = answer(&endpoint, "GET", "/more").await;
    assert_eq!(more.headers()["cache-control"], "no-store");
    assert_eq!(answer_of(&endpoint, "/unwritable").await, 500);
    for name in ["type", "title", "status", "detail"] {
        let why = panics(|| Problem::new(400, "").with(name, 200));
        assert_eq!(why, format!("a problem has a {name} already"));
    }
}

#[tokio::test]
async fn htt_017_a_part_of_a_list() {
    async fn list(page: PageQuery<20>) -> Page<u32> {
        let from = page.after.map_or(0, |after| after.parse().unwrap());
        let to = from + page.limit;
        Page {
            items: (from..to).collect(),
            next: (to < 100).then(|| to.to_string()),
        }
    }
    async fn of_many(page: PageQuery) -> String {
        page.limit.to_string()
    }
    let endpoint = Endpoint::from(Routes::new().get("/", list).get("/many", of_many));
    let first = text(&endpoint, "GET", "/?limit=2").await;
    assert_eq!(first, r#"{"items":[0,1],"next":"2"}"#);
    let last = text(&endpoint, "GET", "/?limit=1&after=99").await;
    assert_eq!(last, r#"{"items":[99],"next":null}"#);
    for (query, limit) in [("", 20), ("?limit=0", 1), ("?limit=1000", 20)] {
        let page = text(&endpoint, "GET", &format!("/{query}")).await;
        let page: serde_json::Value = serde_json::from_str(&page).unwrap();
        assert_eq!(page["items"].as_array().unwrap().len(), limit, "{query}");
    }
    assert_eq!(text(&endpoint, "GET", "/many").await, "50");
    assert_eq!(text(&endpoint, "GET", "/many?limit=9999").await, "500");
    assert_eq!(answer_of(&endpoint, "/?limit=-1").await, 400);
}

#[test]
fn htt_015_a_contract_is_made_of_the_types() {
    async fn change(
        _: User,
        _: Path<u32>,
        _: Query<Search>,
        _: Json<Point>,
    ) -> Result<Created<Point>, Problem> {
        Ok(Created::new(Point { x: 1 }))
    }
    let route = Route::new("/{id}")
        .id("change")
        .summary("Changes it")
        .description("*All* of it")
        .tag("a")
        .tag("b")
        .deprecated()
        .refuses(409, "somebody else has changed it");
    let inner = Routes::<App>::new().put(route, change).get("/", hello);
    let routes = Routes::new().nest("/points", inner).require::<User>();
    let [change, hello] = &routes.contracts()[..] else {
        panic!()
    };
    assert_eq!(change.path, "/points/{id}");
    assert_eq!(change.method, Some(http::Method::PUT));
    assert_eq!(change.id.as_deref(), Some("change"));
    assert_eq!(change.summary.as_deref(), Some("Changes it"));
    assert_eq!(change.description.as_deref(), Some("*All* of it"));
    assert_eq!(change.tags, ["a", "b"]);
    assert!(change.deprecated && !change.internal);
    let body = change.body.as_ref().unwrap();
    assert_eq!(body.media_type, "application/json");
    let point = body.schema.as_ref().unwrap();
    assert_eq!(point.name.as_deref(), Some("Point"));
    assert_eq!(point.schema["properties"]["x"]["type"], "integer");
    assert_eq!(change.path_params.len(), 1);
    assert_eq!(change.query_params[0].name.as_deref(), Some("Search"));

    let mut answers: Vec<_> = change
        .answers
        .iter()
        .map(|answer| {
            let status = answer.status.map_or(0, |status| status.as_u16());
            let kinds = answer.contents.iter().map(|content| &*content.media_type);
            (status, &*answer.description, kinds.collect::<Vec<_>>())
        })
        .collect();
    answers.sort();
    let problem = || vec!["application/problem+json"];
    let expected = [
        (0, "it did not work", problem()),
        (201, "it was created", vec!["application/json"]),
        (
            400,
            "a parameter of the path is not what is expected, or the query is not what is \
             expected, or the body is not what is expected, or the body did not arrive",
            problem(),
        ),
        (401, "nobody has said who asks", problem()),
        (408, "the body took too long", problem()),
        (409, "somebody else has changed it", problem()),
        (413, "the body is too large", problem()),
        (415, "the body is not JSON", problem()),
    ];
    assert_eq!(answers, expected);
    // The group adds its part to a handler that says nothing of it.
    let hello: Vec<_> = hello.answers.iter().map(|answer| answer.status).collect();
    assert_eq!(hello.len(), 2);
    assert!(hello.contains(&Some(http::StatusCode::UNAUTHORIZED)));
}

/// What can be left out by a client is always there in an answer.
#[test]
fn htt_015_what_is_read_and_what_is_written() {
    #[derive(Serialize, Deserialize, JsonSchema)]
    struct Paint {
        #[serde(default)]
        coats: u8,
    }
    let routes = Routes::<()>::new().put("/", async |paint: Json<Paint>| paint);
    let contract = &routes.contracts()[0];
    let read = contract.body.as_ref().unwrap().schema.as_ref().unwrap();
    assert!(read.schema.get("required").is_none());
    let mut written = contract.answers.iter();
    let written = written.find(|it| it.status == Some(http::StatusCode::OK));
    let written = written.unwrap().contents[0].schema.as_ref().unwrap();
    assert_eq!(written.schema["required"], serde_json::json!(["coats"]));
}

#[test]
fn htt_015_an_answer_that_comes_twice() {
    let header = |name, text| Header::new(http::HeaderName::from_static(name), text);
    let answer = |header| Answer::new(200, "yes").header(header);
    let mut contract = Contract::default();
    contract.answers(answer(header("etag", "which one")));
    contract.answers(answer(header("etag", "again")));
    contract.answers(answer(header("age", "how old")));
    assert_eq!(contract.answers.len(), 1);
    let headers = [header("etag", "which one"), header("age", "how old")];
    assert_eq!(contract.answers[0].headers, headers);
}

#[test]
fn htt_015_a_reply_with_another_status() {
    type Both = Result<Status<202, Json<u32>>, Status<200, Problem>>;
    let routes = Routes::<()>::new().get("/", async || -> Both { Ok(Status(Json(1))) });
    let contract = &routes.contracts()[0];
    let answers = contract.answers.iter();
    let answers = answers.map(|it| (it.status.map(|it| it.as_u16()), &*it.description));
    let answers: Vec<_> = answers.collect();
    assert_eq!(
        answers,
        [(Some(202), "Accepted"), (None, "it did not work")]
    );
}

#[tokio::test]
async fn htt_001_other_arguments() {
    async fn all(
        headers: http::HeaderMap,
        uri: http::Uri,
        Extension(number): Extension<u32>,
        mut body: Body,
    ) -> String {
        let body = body.read(10).await.unwrap();
        format!("{:?} {uri} {number} {body:?}", headers["x-user"])
    }
    let endpoint = Endpoint::from(Routes::new().post("/a", all));
    let request = |number: Option<u32>| {
        let mut request = http::Request::post("/a?b").header("x-user", "ann");
        if let Some(number) = number {
            request = request.extension(number);
        }
        request.body(Body::from("body")).unwrap()
    };
    let mut answer = endpoint.ask(request(Some(7))).await;
    let text = answer.body_mut().read(100).await.unwrap();
    assert_eq!(text, r#""ann" /a?b 7 b"body""#);
    let answer = endpoint.ask(request(None)).await;
    assert_eq!(answer.status(), 500, "no layer has put it there");
}

#[test]
fn htt_001_what_can_go_to_another_thread() {
    send::<Request>();
    send::<Response>();
    send::<Endpoint>();
    send::<Next>();
    send::<Routes<()>>();
}

#[test]
fn htt_016_an_answer_without_a_body() {
    async fn wrong() -> Status<204, Json<u32>> {
        Status(Json(1))
    }
    async fn right() -> Status<205, NoContent> {
        Status(NoContent)
    }
    _ = Routes::<()>::new().get("/", right);
    let why = panics(|| Routes::<()>::new().get("/", wrong));
    assert!(why.contains("the status 204 has no body"), "{why}");
}

#[test]
fn htt_017_the_contract_says_how_many() {
    async fn all(_: PageQuery<20>) -> Json<u32> {
        Json(1)
    }
    let contracts = Routes::<()>::new().get("/", all).contracts();
    let limit = &contracts[0].query_params[0].schema["properties"]["limit"];
    let says = [&limit["minimum"], &limit["maximum"], &limit["default"]];
    assert_eq!(says, [1, 20, 20]);
}
