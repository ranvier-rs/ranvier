//! What the pages of the shop and the warehouse ask. Customers have no account: the id of an
//! order is a random number that their browser makes, and whoever knows it may see the order.

use crate::order::{CALLED_OFF, Order, Parcel, Shop, WEBSITE, WORD, Word};
use ranvier::{
    ActError, Caller, Client, End, Outcome, PgStore, Phase, SignalError, StartError, StoreError,
    Workflow,
};
use ranvier_http::http::header::{AUTHORIZATION, CACHE_CONTROL};
use ranvier_http::{
    BodyLimit, Contract, FromRequest, Json, NoContent, OwnSite, Path, Problem, Reply, Request,
    Response, Route, Routes, SafeHeaders, SecurityScheme, State, Status, TimeLimit, Untyped,
};
use ranvier_openapi::{Document, OpenApi, OpenApiError};
use schemars::JsonSchema;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tower_http::services::ServeDir;
use uuid::Uuid;

/// What the handlers need.
pub(crate) struct Api {
    pub(crate) pool: PgPool,
    pub(crate) client: Client<PgStore>,
    pub(crate) order: Workflow<Shop, Order, Parcel>,
    /// The hash of the key of the warehouse: a key is long and random.
    pub(crate) warehouse: [u8; 32],
}

impl Api {
    pub(crate) fn new(
        pool: PgPool,
        client: Client<PgStore>,
        order: Workflow<Shop, Order, Parcel>,
        warehouse: &str,
    ) -> Self {
        Self {
            pool,
            client: client.by(Caller::new(WEBSITE)),
            order,
            warehouse: Sha256::digest(warehouse).into(),
        }
    }
}

/// Why is in the log and not in the answer.
fn broken(error: impl std::fmt::Display) -> Problem {
    tracing::error!(%error, "a request could not be answered");
    Problem::new(503, "try it again later")
}

fn unknown(error: StoreError) -> Problem {
    match error {
        StoreError::NotFound => Problem::new(404, "there is no such order"),
        error => broken(error),
    }
}

#[derive(Serialize, JsonSchema, sqlx::FromRow)]
struct Item {
    name: String,
    cents: i64,
    stock: i32,
}

async fn items(State(api): State<Api>) -> Result<Json<Vec<Item>>, Problem> {
    let items = sqlx::query_as("SELECT name, cents, stock FROM item ORDER BY name");
    items.fetch_all(&api.pool).await.map(Json).map_err(broken)
}

/// Whoever sends the same again orders once.
async fn place(
    State(api): State<Api>,
    Path(id): Path<Uuid>,
    Json(wanted): Json<Order>,
) -> Result<Status<202, NoContent>, Problem> {
    if !(1..=100).contains(&wanted.count) {
        return Err(Problem::new(422, "between 1 and 100 can be ordered"));
    }
    let id = id.to_string();
    match api.client.start(&api.order, &id, &wanted).await {
        Ok(_) => Ok(Status(NoContent)),
        Err(StartError::InputDiffers) => {
            Err(Problem::new(409, "something else was ordered with this id"))
        }
        Err(StartError::NotAccepting) => Err(Problem::new(503, "the shop takes no orders now")),
        Err(error) => Err(broken(error)),
    }
}

/// How an order stands, in the words of a customer.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Standing {
    /// It goes on by itself.
    Working,
    /// It is paid, and waits for the warehouse.
    Paid,
    /// Somebody looks into it.
    Checking,
    Sent,
    /// Nothing is to be paid.
    Failed,
    Cancelled,
    /// Somebody has put it right by hand. What was paid and sent is as they have left it.
    Settled,
}

#[derive(Serialize, JsonSchema)]
struct Shown {
    standing: Standing,
    /// If it has failed.
    reason: Option<String>,
    /// If it is sent.
    tracking: Option<String>,
}

async fn show(State(api): State<Api>, Path(id): Path<Uuid>) -> Result<Json<Shown>, Problem> {
    let id = id.to_string();
    let known = api.client.explain(&id).await.map_err(unknown)?;
    let (mut reason, mut tracking) = (None, None);
    let standing = match known.summary.state {
        Phase::Completed => {
            let ended = api.client.wait(&api.order, &id).await.map_err(unknown)?;
            if let Outcome::Ended(End::Completed(parcel)) = ended {
                tracking = Some(parcel.tracking);
            }
            Standing::Sent
        }
        // The wait may be over before the cancellation is there.
        Phase::Failed if known.summary.reason.as_deref() == Some(CALLED_OFF) => Standing::Cancelled,
        // The steps refuse in words that are also for customers.
        Phase::Failed => {
            reason = known.summary.reason;
            Standing::Failed
        }
        Phase::Cancelled => Standing::Cancelled,
        Phase::Closed => Standing::Settled,
        Phase::Held => Standing::Checking,
        _ if known.awaited.iter().any(|it| it.what == "signal") => Standing::Paid,
        _ => Standing::Working,
    };
    Ok(Json(Shown {
        standing,
        reason,
        tracking,
    }))
}

/// What was paid goes back.
async fn cancel(
    State(api): State<Api>,
    Path(id): Path<Uuid>,
) -> Result<Status<202, NoContent>, Problem> {
    let id = id.to_string();
    // From here on the warehouse cannot say any more that it is on its way.
    match api.client.signal(&id, &WORD, &Word::CalledOff).await {
        Ok(()) => {}
        Err(SignalError::Store(error)) => return Err(unknown(error)),
        Err(SignalError::AlreadyAnswered | SignalError::TooLate) => {
            return Err(Problem::new(409, "it is too late for that"));
        }
        Err(error) => return Err(broken(error)),
    }
    // It need not come to the end of the wait first.
    match api.client.cancel(&id).await {
        Ok(()) => Ok(Status(NoContent)),
        Err(ActError::Store(error)) => Err(unknown(error)),
        Err(error) => Err(broken(error)),
    }
}

/// Somebody in the warehouse. They all have the same key.
struct Warehouse;

impl FromRequest<Api> for Warehouse {
    fn describe(contract: &mut Contract) {
        contract.needs([SecurityScheme::bearer()]);
    }

    async fn from_request(request: &mut Request, api: &Arc<Api>) -> Result<Self, Response> {
        let header = request.headers().get(AUTHORIZATION);
        let key = header.and_then(|header| header.to_str().ok()?.strip_prefix("Bearer "));
        let is_known = key.is_some_and(|key| Sha256::digest(key)[..] == api.warehouse);
        let refused = || Problem::new(401, "this is not the key of the warehouse");
        is_known.then_some(Self).ok_or(refused().into_response())
    }
}

#[derive(Serialize, JsonSchema, sqlx::FromRow)]
struct ToPack {
    id: String,
    item: String,
    count: i32,
    address: String,
}

async fn to_pack(State(api): State<Api>) -> Result<Json<Vec<ToPack>>, Problem> {
    let all =
        sqlx::query_as("SELECT id, item, count, address FROM to_pack ORDER BY since LIMIT 100");
    all.fetch_all(&api.pool).await.map(Json).map_err(broken)
}

async fn sent(
    State(api): State<Api>,
    Path(id): Path<Uuid>,
    Json(parcel): Json<Parcel>,
) -> Result<NoContent, Problem> {
    let mut warehouse = Caller::new("warehouse");
    warehouse.roles.push("warehouse".to_owned());
    let by = api.client.by(warehouse);
    match by.signal(&id.to_string(), &WORD, &Word::Sent(parcel)).await {
        Ok(()) => Ok(NoContent),
        Err(SignalError::Store(error)) => Err(unknown(error)),
        Err(SignalError::AlreadyAnswered | SignalError::TooLate) => Err(Problem::new(
            409,
            "do not send it: the order is cancelled, or it was sent already",
        )),
        Err(error) => Err(Problem::new(409, error.to_string())),
    }
}

fn api() -> Routes<Api> {
    let route = |id: &str, path: &str, summary: &str| Route::new(path).id(id).summary(summary);
    let nowhere = "there is no such order";
    let customers = Routes::new()
        .get(route("listItems", "/items", "What there is"), items)
        .put(
            route("placeOrder", "/orders/{id}", "Order something")
                .refuses(409, "something else was ordered with this id"),
            place,
        )
        .get(
            route("showOrder", "/orders/{id}", "How an order stands").refuses(404, nowhere),
            show,
        )
        .delete(
            route("cancelOrder", "/orders/{id}", "Cancel an order")
                .refuses(404, nowhere)
                .refuses(409, "it is too late for that"),
            cancel,
        );
    let warehouse = Routes::new()
        .get(
            route("listToPack", "/orders", "What has to be packed"),
            to_pack,
        )
        .put(
            route(
                "orderSent",
                "/orders/{id}/parcel",
                "Say that a parcel is on its way",
            )
            .refuses(404, nowhere)
            .refuses(409, "it does not wait for a parcel"),
            sent,
        )
        .require::<Warehouse>();
    Routes::new()
        .nest("/", customers)
        .nest("/warehouse", warehouse)
        .policy(SafeHeaders::new().with(CACHE_CONTROL, "no-store"))
        .policy(BodyLimit(16 << 10))
        .policy(TimeLimit(Duration::from_secs(10)))
}

/// What clients are made of.
pub(crate) fn document() -> Result<Document, OpenApiError> {
    let api = Routes::new().nest("/api", api());
    OpenApi::new("Shop", "1.0.0").document(&api.contracts())
}

/// The API, and the pages that use it.
pub(crate) fn routes(pages: PathBuf) -> Result<Routes<Api>, OpenApiError> {
    let document = document()?;
    let show = move || std::future::ready(Untyped(document.clone()));
    let pages = Routes::new()
        .service("/", ServeDir::new(pages))
        .policy(SafeHeaders::new().with(CACHE_CONTROL, "no-cache"));
    Ok(Routes::new()
        .nest("/api", api())
        .get(Route::new("/openapi.json").internal(), show)
        .nest("/", pages)
        .policy(SafeHeaders::new())
        .policy(OwnSite::only()))
}
