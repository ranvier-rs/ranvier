//! The bank: what the shop asks it, and one to try it out with.

use ranvier::Failure;
use ranvier_http::http::header::AUTHORIZATION;
use ranvier_http::http::{HeaderMap, StatusCode};
use ranvier_http::{Endpoint, Json, NoContent, Path, Problem, Routes, State};
use reqwest::redirect::Policy;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

const KEY: &str = "idempotency-key";

/// Where the money of an order is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub(crate) struct Payment {
    pub(crate) payment: String,
}

#[derive(Serialize, Deserialize, JsonSchema)]
struct Charge {
    /// Whoever looks at the payment finds the order.
    order: String,
    card: String,
    cents: i64,
}

pub(crate) struct Bank {
    http: reqwest::Client,
    url: String,
    token: String,
}

impl Bank {
    pub(crate) fn new(url: String, token: String) -> reqwest::Result<Self> {
        let http = reqwest::Client::builder()
            // Another address would get the token, and a `GET`.
            .redirect(Policy::none())
            .timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self { http, url, token })
    }

    pub(crate) async fn charge(
        &self,
        order: &str,
        key: &str,
        card: &str,
        cents: i64,
    ) -> Result<Payment, Failure> {
        let (order, card) = (order.to_owned(), card.to_owned());
        let request = self.http.post(format!("{}/payments", self.url));
        let request = request
            .header(KEY, key)
            .json(&Charge { order, card, cents });
        let answer = self.ask(request).await?;
        // It says that it has the money, but not where.
        let unreadable = |_| Failure::unknown("the answer of the bank cannot be read");
        answer.json().await.map_err(unreadable)
    }

    pub(crate) async fn pay_back(&self, payment: &str) -> Result<(), Failure> {
        let url = format!("{}/payments/{payment}", self.url);
        self.ask(self.http.delete(url)).await?;
        Ok(())
    }

    /// Whether something has happened is what matters about an answer that is no yes.
    async fn ask(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response, Failure> {
        let answer = match request.bearer_auth(&self.token).send().await {
            Ok(answer) => answer,
            Err(error) if error.is_connect() => {
                return Err(Failure::temporary("the bank cannot be reached"));
            }
            Err(_) => return Err(Failure::unknown("the bank did not answer")),
        };
        match answer.status() {
            status if status.is_success() => Ok(answer),
            StatusCode::PAYMENT_REQUIRED => Err(Failure::refused("the card was declined")),
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => {
                Err(Failure::temporary("the bank is busy"))
            }
            status if status.is_server_error() => Err(Failure::unknown(
                "the bank did not say whether it has done it",
            )),
            StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND | StatusCode::UNPROCESSABLE_ENTITY => {
                Err(Failure::refused("the bank does not take it"))
            }
            // A 409 can say that an attempt before this one is still under way. And if the
            // bank does not know the shop, no customer can do anything about it.
            status => Err(Failure::unknown(format!("the bank says {status}"))),
        }
    }
}

#[derive(Clone, Serialize, JsonSchema)]
struct Booked {
    order: String,
    key: String,
    card: String,
    cents: i64,
    is_paid_back: bool,
}

type Books<'a> = MutexGuard<'a, BTreeMap<String, Booked>>;

/// A bank in memory. It declines the card `declined`, and never says anything about the card
/// `silent`, although it takes the money.
#[derive(Default)]
struct TestBank {
    token: String,
    /// By the name of the payment.
    booked: Mutex<BTreeMap<String, Booked>>,
}

impl TestBank {
    /// For whoever has the token.
    fn booked(&self, headers: &HeaderMap) -> Result<Books<'_>, Problem> {
        let expected = format!("Bearer {}", self.token);
        let is_known = headers.get(AUTHORIZATION).is_some_and(|it| *it == expected);
        if !is_known {
            return Err(Problem::new(401, "who are you?"));
        }
        Ok(self.booked.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

async fn charge(
    State(bank): State<TestBank>,
    headers: HeaderMap,
    Json(Charge { order, card, cents }): Json<Charge>,
) -> Result<Json<Payment>, Problem> {
    let mut booked = bank.booked(&headers)?;
    let key = headers.get(KEY).and_then(|key| key.to_str().ok());
    let key = key.ok_or_else(|| Problem::new(400, "there is no key"))?;
    if card == "declined" {
        return Err(Problem::new(402, "the card was declined"));
    }
    let is_silent = card == "silent";
    let payment = match booked.iter().find(|(_, it)| it.key == key) {
        Some((payment, _)) => payment.clone(),
        None => {
            let payment = format!("p-{}", booked.len() + 1);
            let it = Booked {
                order,
                key: key.to_owned(),
                card,
                cents,
                is_paid_back: false,
            };
            booked.insert(payment.clone(), it);
            payment
        }
    };
    if is_silent {
        return Err(Problem::new(504, "something in the middle gave up"));
    }
    Ok(Json(Payment { payment }))
}

async fn pay_back(
    State(bank): State<TestBank>,
    headers: HeaderMap,
    Path(payment): Path<String>,
) -> Result<NoContent, Problem> {
    let mut booked = bank.booked(&headers)?;
    let nothing = || Problem::new(404, "there is no such payment");
    booked.get_mut(&payment).ok_or_else(nothing)?.is_paid_back = true;
    Ok(NoContent)
}

/// For whoever has to find out what has happened.
async fn show(
    State(bank): State<TestBank>,
    headers: HeaderMap,
) -> Result<Json<BTreeMap<String, Booked>>, Problem> {
    Ok(Json(bank.booked(&headers)?.clone()))
}

pub(crate) fn test_bank(token: String) -> Endpoint {
    let bank = TestBank {
        token,
        ..TestBank::default()
    };
    Routes::new()
        .get("/payments", show)
        .post("/payments", charge)
        .delete("/payments/{payment}", pay_back)
        .with_state(Arc::new(bank))
}
