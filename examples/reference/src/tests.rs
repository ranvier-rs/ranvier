//! Most need a database: `RANVIER_TEST_PG=postgres://… cargo test -- --ignored`. The pages
//! are tested in `web/tests`.

use super::*;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::task::JoinHandle;
use uuid::Uuid;

/// A review shows what changes for clients.
#[test]
fn the_document_is_current() {
    let document = api::document().unwrap();
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/openapi.json");
    if std::env::var_os("UPDATE_OPENAPI").is_some() {
        document.write_file(file).unwrap();
    }
    document.check_file(file).unwrap();
}

/// A shop in a schema of its own, with a bank of its own.
struct Open {
    shop: SocketAddr,
    operators: SocketAddr,
    bank: SocketAddr,
    config: Config,
    pool: PgPool,
    stop: oneshot::Sender<()>,
    runs: JoinHandle<()>,
}

impl Open {
    async fn new(name: &str) -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let schema = format!("reference_{name}_{}", now.as_micros());
        let url = std::env::var("RANVIER_TEST_PG").expect("RANVIER_TEST_PG names a database");
        let mut config = Config::read().unwrap();
        config.database = url.parse().unwrap();
        config.secrets.0 = std::env::temp_dir().join(&schema);
        config.schema = schema;
        config.bank_attempts = 3;
        config.secrets.write().unwrap();
        (config.listen, config.operators) =
            (([127, 0, 0, 1], 0).into(), ([127, 0, 0, 1], 0).into());

        let bank = test_bank(config.secrets.text("bank.token").unwrap());
        let bank = Server::bind(config.listen, bank).unwrap();
        let address = bank.address();
        config.bank = format!("http://{address}");
        tokio::spawn(bank.run(std::future::pending()));

        let telemetry = Observe::new("shop").start().unwrap();
        let pool = config.pool().await.unwrap();
        let parts = parts(&config, pool.clone(), &telemetry).await.unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let (shop, operators) = (parts.shop, parts.operators);
        let runs = tokio::spawn(async move {
            let ended = parts.service.run(async { _ = stopped.await }).await;
            ended.unwrap();
        });
        Self {
            shop,
            operators,
            bank: address,
            config,
            pool,
            stop,
            runs,
        }
    }

    async fn ask(
        &self,
        (address, token): (SocketAddr, &str),
        method: Method,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut request = reqwest::Client::new().request(method, format!("http://{address}{path}"));
        if !token.is_empty() {
            request = request.bearer_auth(self.config.secrets.text(token).unwrap());
        }
        if !body.is_null() {
            request = request.json(&body);
        }
        let answer = request.send().await.unwrap();
        let status = answer.status();
        (status, answer.json().await.unwrap_or_default())
    }

    async fn customer(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        self.ask((self.shop, ""), method, path, body).await
    }

    async fn operator(&self, name: &str, method: Method, path: &str, body: Value) -> Value {
        let who = (self.operators, name);
        let (status, answer) = self.ask(who, method, path, body).await;
        assert!(status.is_success(), "{status} {answer}");
        answer
    }

    async fn order(&self, item: &str, count: u8, card: &str) -> String {
        let id = Uuid::new_v4().to_string();
        let order = json!({"item": item, "count": count, "card": card, "address": "Here 1"});
        // Whoever clicks twice orders once.
        for _ in 0..2 {
            let path = format!("/api/orders/{id}");
            let (status, answer) = self.customer(Method::PUT, &path, order.clone()).await;
            assert_eq!(status, 202, "{answer}");
        }
        id
    }

    /// Waits until an order stands like this.
    async fn stands(&self, id: &str, standing: &str) -> Value {
        for _ in 0..600 {
            let path = format!("/api/orders/{id}");
            let (_, shown) = self.customer(Method::GET, &path, Value::Null).await;
            if shown["standing"] == standing {
                return shown;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{id} is not {standing}");
    }

    async fn stock(&self, item: &str) -> i64 {
        let (_, items) = self.customer(Method::GET, "/api/items", Value::Null).await;
        let mut items = items.as_array().unwrap().iter();
        let item = items.find(|it| it["name"] == item).unwrap();
        item["stock"].as_i64().unwrap()
    }

    async fn booked(&self) -> Vec<Value> {
        let bank = (self.bank, "bank.token");
        let (_, all) = self.ask(bank, Method::GET, "/payments", Value::Null).await;
        all.as_object().unwrap().values().cloned().collect()
    }

    async fn close(self) {
        drop(self.stop);
        self.runs.await.unwrap();
        let drop = format!("DROP SCHEMA {} CASCADE", self.config.schema);
        sqlx::raw_sql(AssertSqlSafe(drop))
            .execute(&self.pool)
            .await
            .unwrap();
        std::fs::remove_dir_all(&self.config.secrets.0).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "it needs a database"]
async fn an_order_is_sent_or_undone() {
    let open = Open::new("orders").await;
    let id = open.order("globe", 2, "1234").await;
    open.stands(&id, "paid").await;
    assert_eq!(open.stock("globe").await, 1);
    let too_many = open.order("globe", 2, "1234").await;
    let shown = open.stands(&too_many, "failed").await;
    assert_eq!(shown["reason"], "there are not enough of them");

    let (status, _) = open
        .customer(Method::GET, "/api/warehouse/orders", Value::Null)
        .await;
    assert_eq!(status, 401);
    let warehouse = (open.shop, "warehouse.token");
    let path = "/api/warehouse/orders";
    let (_, to_pack) = open.ask(warehouse, Method::GET, path, Value::Null).await;
    assert_eq!(
        to_pack,
        json!([{"id": id, "item": "globe", "count": 2, "address": "Here 1"}])
    );
    let path = format!("{path}/{id}/parcel");
    let parcel = json!({"tracking": "t-1"});
    let (status, _) = open.ask(warehouse, Method::PUT, &path, parcel).await;
    assert_eq!(status, 204);
    assert_eq!(open.stands(&id, "sent").await["tracking"], "t-1");
    let path = format!("/api/orders/{id}");
    let (status, _) = open.customer(Method::DELETE, &path, Value::Null).await;
    assert_eq!(status, 409);

    let declined = open.order("map", 7, "declined").await;
    let shown = open.stands(&declined, "failed").await;
    assert_eq!(shown["reason"], "the card was declined");
    let changed = open.order("map", 7, "1234").await;
    open.stands(&changed, "paid").await;
    let path = format!("/api/orders/{changed}");
    let (status, _) = open.customer(Method::DELETE, &path, Value::Null).await;
    assert_eq!(status, 202);
    open.stands(&changed, "cancelled").await;
    assert_eq!(open.stock("map").await, 1000);
    let booked = open.booked().await;
    let paid_back: Vec<_> = booked.iter().map(|it| &it["is_paid_back"]).collect();
    assert_eq!(paid_back, [false, true]);
    let (_, to_pack) = open
        .ask(warehouse, Method::GET, "/api/warehouse/orders", Value::Null)
        .await;
    assert_eq!(to_pack, json!([]));
    open.close().await;
}

/// The parcel is on its way, and the order has not gone on yet: nobody gets the money back.
/// And if it is cancelled first, the warehouse hears that it must not send it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "it needs a database"]
async fn either_it_is_sent_or_it_is_cancelled() {
    let open = Open::new("either").await;
    let warehouse = (open.shop, "warehouse.token");
    let parcel = json!({"tracking": "t-1"});
    for (is_sent, standing) in [(true, "sent"), (false, "cancelled")] {
        let id = open.order("globe", 1, "1234").await;
        open.stands(&id, "paid").await;
        let operate = async |what: &str| {
            let path = format!("/v1/executions/{id}/{what}");
            open.operator("kim.token", Method::POST, &path, Value::Null)
                .await;
        };
        operate("pause").await;
        let (order, path) = (
            format!("/api/orders/{id}"),
            format!("/api/warehouse/orders/{id}/parcel"),
        );
        let send = async || {
            let asked = open.ask(warehouse, Method::PUT, &path, parcel.clone());
            asked.await.0.as_u16()
        };
        let cancel = async || {
            let asked = open.customer(Method::DELETE, &order, Value::Null);
            asked.await.0.as_u16()
        };
        if is_sent {
            assert_eq!((send().await, cancel().await), (204, 409));
        } else {
            assert_eq!((cancel().await, send().await), (202, 409));
        }
        operate("resume").await;
        open.stands(&id, standing).await;
    }
    assert_eq!(open.stock("globe").await, 2);
    open.close().await;
}

/// The bank takes the money and never says so.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "it needs a database"]
async fn two_people_find_out_what_the_bank_did() {
    let open = Open::new("bank").await;
    let id = open.order("atlas", 1, "silent").await;
    open.stands(&id, "checking").await;
    let booked = open.booked().await;
    assert_eq!(booked.len(), 1, "asked three times");

    let path = format!("/v1/executions/{id}");
    let seen = open
        .operator("kim.token", Method::GET, &path, Value::Null)
        .await;
    assert!(!seen.to_string().contains("Here 1"), "{seen}");
    let offers = seen["offers"].as_array().unwrap();
    assert!(
        offers
            .iter()
            .any(|it| it["idempotency_key"] == booked[0]["key"])
    );
    let revision = &seen["execution"]["revision"];
    let path = format!("{path}/actions");
    let action = json!({"kind": "happened", "step": "charge", "value": {"payment": "p-1"}});
    let said = json!({"revision": revision, "reason": "the bank has it", "action": action});
    let said = open.operator("kim.token", Method::POST, &path, said).await;
    assert_eq!(said["outcome"], "proposed");
    let said = json!({"revision": said["revision"], "action": {"kind": "approve"}});
    open.operator("lee.token", Method::POST, &path, said).await;
    open.stands(&id, "paid").await;

    let log = open
        .operator("kim.token", Method::GET, "/v1/audit", Value::Null)
        .await;
    let log = log["items"].as_array().unwrap().iter();
    let by: Vec<_> = log
        .map(|it| it["by"]["subject"].as_str().unwrap_or_default())
        .collect();
    // Before it is done, and after.
    assert_eq!(by, ["lee", "lee", "kim", "kim"]);
    open.close().await;
}
