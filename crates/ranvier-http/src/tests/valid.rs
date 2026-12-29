//! Values that break the rules of their type.

use super::*;
use serde_json::{Value, json};
use validator::{Validate, ValidationError};

#[derive(Deserialize, JsonSchema, Validate)]
#[serde(rename_all = "camelCase")]
struct Line {
    #[validate(range(min = 1, message = "at least one"))]
    how_many: u32,
}

#[derive(Deserialize, JsonSchema, Validate)]
#[validate(schema(function = "adds_up"))]
#[serde(rename_all = "camelCase")]
struct Purchase {
    #[validate(length(min = 2, max = 4), contains(pattern = "n"))]
    first_name: String,
    #[validate(email)]
    mail: Option<String>,
    #[validate(nested)]
    all_lines: Vec<Line>,
    #[validate(nested)]
    gift: Option<Line>,
    #[serde(rename = "entirely/else")]
    #[validate(nested)]
    other: Line,
    #[serde(flatten)]
    #[validate(nested)]
    more: More,
}

#[derive(Deserialize, JsonSchema, Validate)]
#[serde(rename_all = "camelCase")]
struct More {
    #[validate(length(max = 1))]
    short_note: String,
}

fn adds_up(purchase: &Purchase) -> Result<(), ValidationError> {
    match purchase.all_lines.len() {
        1 => Err(ValidationError::new("one_is_lonely")),
        _ => Ok(()),
    }
}

async fn send(endpoint: &Endpoint, body: &Value) -> (u16, Value) {
    let request = http::Request::post("/").header("content-type", "application/json");
    let request = request.body(Body::from(body.to_string())).unwrap();
    let mut answer = endpoint.ask(request).await;
    let status = answer.status().as_u16();
    let body = answer.body_mut().read(10_000).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

#[tokio::test]
async fn htt_019_every_rule_that_is_broken() {
    async fn buy(Valid(Json(_)): Valid<Json<Purchase>>) -> NoContent {
        NoContent
    }
    let endpoint = Endpoint::from(Routes::new().post("/", buy));
    let good = json!({"firstName": "Ann", "allLines": [], "shortNote": "",
        "entirely/else": {"howMany": 1}});
    assert_eq!(send(&endpoint, &good).await.0, 204);
    let bad = json!({
        "firstName": "A", "mail": "secret", "allLines": [{"howMany": 0}],
        "gift": {"howMany": 0}, "entirely/else": {"howMany": 0}, "shortNote": "long",
    });
    let (status, body) = send(&endpoint, &bad).await;
    assert_eq!(status, 422);
    let rule = |pointer, code| json!({"pointer": pointer, "code": code});
    let range = |pointer| json!({"pointer": pointer, "code": "range", "detail": "at least one"});
    assert_eq!(
        body,
        json!({
            "title": "Unprocessable Entity",
            "status": 422,
            "detail": "some values do not follow the rules",
            "errors": [
                range("/allLines/0/howMany"),
                rule("/firstName", "contains"),
                rule("/firstName", "length"),
                range("/gift/howMany"),
                rule("/mail", "email"),
                // The name for clients cannot be found out.
                range("/other/how_many"),
                rule("/shortNote", "length"),
            ],
        })
    );
    // What concerns the whole is looked at if every field is right.
    let mut lonely = good;
    lonely["allLines"] = json!([{"howMany": 1}]);
    let (_, body) = send(&endpoint, &lonely).await;
    assert_eq!(body["errors"], json!([rule("", "one_is_lonely")]));
    // One that cannot be read at all is something else.
    assert_eq!(send(&endpoint, &json!({"firstName": 1})).await.0, 400);
}

/// What a field is called says whether it is in the same object.
#[tokio::test]
async fn htt_019_a_name_that_is_there_twice() {
    #[derive(Deserialize, JsonSchema, Validate)]
    struct Gift {
        #[validate(range(min = 1))]
        size: u32,
        #[validate(nested)]
        inner: Size,
    }
    #[derive(Deserialize, JsonSchema, Validate)]
    struct Size {
        #[validate(range(min = 1))]
        size: u32,
    }
    async fn give(_: Valid<Json<Gift>>) -> NoContent {
        NoContent
    }
    let endpoint = Endpoint::from(Routes::new().post("/", give));
    let gift = json!({"size": 1, "inner": {"size": 0}});
    let (_, body) = send(&endpoint, &gift).await;
    assert_eq!(body["errors"][0]["pointer"], "/inner/size");
}

#[tokio::test]
async fn htt_019_also_in_a_path_and_a_query() {
    type Both = (Valid<Path<Line>>, Valid<Query<Line>>);
    async fn both(_: Valid<Path<Line>>, _: Valid<Query<Line>>) -> NoContent {
        let _: Option<Both> = None;
        NoContent
    }
    let endpoint = Endpoint::from(Routes::new().get("/{howMany}", both));
    for (path, status) in [
        ("/1?howMany=1", 204),
        ("/0?howMany=1", 422),
        ("/1?howMany=0", 422),
        ("/x?howMany=1", 400),
    ] {
        let answer = answer(&endpoint, "GET", path).await;
        assert_eq!(answer.status(), status, "{path}");
    }
}

#[test]
fn htt_019_the_contract_has_the_rules() {
    let routes = Routes::<()>::new().post("/", async |_: Valid<Json<Purchase>>| NoContent);
    let contract = &routes.contracts()[0];
    let body = contract.body.as_ref().unwrap().schema.as_ref().unwrap();
    assert_eq!(body.schema["properties"]["firstName"]["maxLength"], 4);
    assert_eq!(
        body.schema["$defs"]["Line"]["properties"]["howMany"]["minimum"],
        1
    );
    let mut answers = contract.answers.iter();
    let refusal = answers.find(|it| it.status == Some(http::StatusCode::UNPROCESSABLE_ENTITY));
    let content = &refusal.unwrap().contents[0];
    assert_eq!(content.media_type, "application/problem+json");
    let schema = content.schema.as_ref().unwrap();
    assert_eq!(schema.name.as_deref(), Some("InvalidProblem"));
}
