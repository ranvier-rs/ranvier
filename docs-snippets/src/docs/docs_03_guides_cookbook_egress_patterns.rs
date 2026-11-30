// Generated from docs/03_guides/cookbook_egress_patterns.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_egress_patterns.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use hmac::{Hmac, Mac};
use ranvier_core::prelude::*;
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WebhookPayload {
    pub url: String,
    pub secret: String,
    pub event_type: String,
    pub body: serde_json::Value,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DeliveryResult {
    pub status: u16,
    pub url: String,
    pub duration_ms: u64,
}

#[derive(Clone)]
pub struct WebhookDelivery {
    client: reqwest::Client,
}

impl WebhookDelivery {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                .build()
                .expect("reqwest client"),
        }
    }
}

#[async_trait]
impl Transition<WebhookPayload, DeliveryResult> for WebhookDelivery {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        payload: WebhookPayload,
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<DeliveryResult, Self::Error> {
        let body_bytes = try_outcome!(serde_json::to_vec(&payload.body));

        // HMAC-SHA256 signature
        let mut mac = try_outcome!(HmacSha256::new_from_slice(payload.secret.as_bytes()));
        mac.update(&body_bytes);
        let signature = hex::encode(mac.finalize().into_bytes());

        let start = std::time::Instant::now();

        let response = try_outcome!(
            self.client
                .post(&payload.url)
                .header("Content-Type", "application/json")
                .header("X-Webhook-Signature", format!("sha256={signature}"))
                .header("X-Webhook-Event", &payload.event_type)
                .body(body_bytes)
                .send()
                .await
        );

        let status = response.status().as_u16();
        let duration_ms = start.elapsed().as_millis() as u64;

        if status >= 200 && status < 300 {
            Outcome::next(DeliveryResult {
                status,
                url: payload.url,
                duration_ms,
            })
        } else {
            Outcome::fault(format!(
                "webhook delivery failed: HTTP {status} from {}",
                payload.url
            ))
        }
    }
}
}

// docs/03_guides/cookbook_egress_patterns.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DeliveryResult { pub status: u16, pub url: String, pub duration_ms: u64 }
use ranvier_core::prelude::*;
use ranvier_runtime::Axon;

#[derive(Debug, Clone)]
pub enum DeliveryOutcome {
    Delivered(DeliveryResult),
    Retryable(String),
    PermanentFailure(String),
}

pub struct ClassifyResponse;

#[async_trait]
impl Transition<DeliveryResult, DeliveryOutcome> for ClassifyResponse {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        result: DeliveryResult,
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<DeliveryOutcome, Self::Error> {
        match result.status {
            200..=299 => Outcome::next(DeliveryOutcome::Delivered(result)),
            429 => Outcome::next(DeliveryOutcome::Retryable(
                "rate limited — retry after backoff".into(),
            )),
            500..=599 => Outcome::next(DeliveryOutcome::Retryable(
                format!("server error {}", result.status),
            )),
            _ => Outcome::next(DeliveryOutcome::PermanentFailure(
                format!("client error {} — not retryable", result.status),
            )),
        }
    }
}
}

// docs/03_guides/cookbook_egress_patterns.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::event::DlqSink;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WebhookPayload { pub url: String, pub secret: String, pub event_type: String, pub body: serde_json::Value }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DeliveryResult { pub status: u16, pub url: String, pub duration_ms: u64 }
#[derive(Clone)]
pub struct WebhookDelivery;
impl WebhookDelivery { pub fn new() -> Self { WebhookDelivery } }
#[async_trait]
impl ranvier_core::Transition<WebhookPayload, DeliveryResult> for WebhookDelivery {
    type Error = String;
    type Resources = ();
    async fn run(&self, _payload: WebhookPayload, _resources: &(), _bus: &mut ranvier_core::Bus) -> ranvier_core::Outcome<DeliveryResult, String> { todo!() }
}
pub struct WebhookFailureSink;
impl WebhookFailureSink { pub fn new(_queue: &str) -> Self { WebhookFailureSink } }
#[async_trait]
impl DlqSink for WebhookFailureSink {
    async fn store_dead_letter(&self, _workflow_id: &str, _circuit_label: &str, _node_id: &str, _error_msg: &str, _payload: &[u8]) -> Result<(), String> { todo!() }
}
fn _example() {
use ranvier_core::prelude::*;
use ranvier_runtime::{Axon, RetryPolicy};
use std::time::Duration;

let webhook_pipeline = Axon::typed::<WebhookPayload, String>("webhook-deliver")
    .then_with_retry(
        WebhookDelivery::new(),
        RetryPolicy::exponential(3, Duration::from_secs(1), 2.0, Duration::from_secs(30)),
    )
    .with_dlq_policy(DlqPolicy::SendToDlq)
    .with_dlq_sink(WebhookFailureSink::new("webhook-failures"));
}
}

// docs/03_guides/cookbook_egress_patterns.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
use ranvier_runtime::{Axon, RetryPolicy};
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WebhookPayload { pub url: String, pub secret: String, pub event_type: String, pub body: serde_json::Value }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DeliveryResult { pub status: u16, pub url: String, pub duration_ms: u64 }
#[derive(Clone)]
pub struct WebhookDelivery;
impl WebhookDelivery { pub fn new() -> Self { WebhookDelivery } }
#[async_trait]
impl Transition<WebhookPayload, DeliveryResult> for WebhookDelivery {
    type Error = String;
    type Resources = ();
    async fn run(&self, _payload: WebhookPayload, _resources: &(), _bus: &mut Bus) -> Outcome<DeliveryResult, String> { todo!() }
}
fn _example() {
// DLQ items are visible via Inspector REST API:
// GET /api/v1/dlq?queue=webhook-failures
//
// Manual replay:
// POST /api/v1/dlq/webhook-failures/replay/{item_id}

// Programmatic DLQ processing: the input is the stored JSON payload
let replay_pipeline = Axon::typed::<serde_json::Value, String>("dlq-replay")
    .then_fn("extract-payload", |item, _bus| {
        let payload: WebhookPayload = try_outcome!(serde_json::from_value(item));
        Outcome::next(payload)
    })
    .then_with_retry(WebhookDelivery::new(), RetryPolicy::exponential_default(5, 5_000));
}
}

// docs/03_guides/cookbook_egress_patterns.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn _example() {
use ranvier::prelude::*;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Notification {
    pub channel: NotificationChannel,
    pub recipient: String,
    pub subject: String,
    pub body: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum NotificationChannel {
    Email,
    Slack,
    Sms,
}

#[transition]
async fn route_notification(notif: Notification) -> Outcome<String, String> {
    match notif.channel {
        NotificationChannel::Email => send_email(&notif).await,
        NotificationChannel::Slack => send_slack(&notif).await,
        NotificationChannel::Sms => send_sms(&notif).await,
    }
}

let notification_pipeline = Axon::typed::<Notification, String>("notify")
    .then(route_notification);
async fn send_email(_notif: &Notification) -> Outcome<String, String> { todo!() }
async fn send_slack(_notif: &Notification) -> Outcome<String, String> { todo!() }
async fn send_sms(_notif: &Notification) -> Outcome<String, String> { todo!() }
}
}

// docs/03_guides/cookbook_egress_patterns.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
#[derive(Debug, Clone)]
pub enum NotificationChannel { Email, Slack, Sms }
#[derive(Debug, Clone)]
pub struct Notification { pub channel: NotificationChannel, pub recipient: String, pub subject: String, pub body: String }
async fn send_slack(notif: &Notification) -> Outcome<String, String> {
    let webhook_url = try_outcome!(std::env::var("SLACK_WEBHOOK_URL"), "SLACK_WEBHOOK_URL not set");

    let client = reqwest::Client::new();
    let response = try_outcome!(
        client
            .post(&webhook_url)
            .json(&serde_json::json!({
                "text": format!("*{}*\n{}", notif.subject, notif.body),
            }))
            .send()
            .await
    );

    if response.status().is_success() {
        Outcome::next(format!("slack sent to {}", notif.recipient))
    } else {
        Outcome::fault(format!("slack failed: {}", response.status()))
    }
}
}

// docs/03_guides/cookbook_egress_patterns.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
#[derive(Debug, Clone)]
pub enum NotificationChannel { Email, Slack, Sms }
#[derive(Debug, Clone)]
pub struct Notification { pub channel: NotificationChannel, pub recipient: String, pub subject: String, pub body: String }
async fn send_sms(notif: &Notification) -> Outcome<String, String> {
    let account_sid = try_outcome!(std::env::var("TWILIO_ACCOUNT_SID"), "TWILIO_ACCOUNT_SID not set");
    let auth_token = try_outcome!(std::env::var("TWILIO_AUTH_TOKEN"), "TWILIO_AUTH_TOKEN not set");
    let from_number = try_outcome!(std::env::var("TWILIO_FROM_NUMBER"), "TWILIO_FROM_NUMBER not set");

    let client = reqwest::Client::new();
    let url = format!(
        "https://api.twilio.com/2010-04-01/Accounts/{account_sid}/Messages.json"
    );

    let body = format!("{}: {}", notif.subject, notif.body);
    let response = try_outcome!(
        client
            .post(&url)
            .basic_auth(&account_sid, Some(&auth_token))
            .form(&[
                ("To", notif.recipient.as_str()),
                ("From", from_number.as_str()),
                ("Body", body.as_str()),
            ])
            .send()
            .await
    );

    if response.status().is_success() {
        Outcome::next(format!("sms sent to {}", notif.recipient))
    } else {
        Outcome::fault(format!("sms failed: {}", response.status()))
    }
}
}

// docs/03_guides/cookbook_egress_patterns.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum NotificationChannel { Email, Slack, Sms }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Notification { pub channel: NotificationChannel, pub recipient: String, pub subject: String, pub body: String }
async fn send_email(_notif: &Notification) -> Outcome<String, String> { todo!() }
async fn send_slack(_notif: &Notification) -> Outcome<String, String> { todo!() }
async fn send_sms(_notif: &Notification) -> Outcome<String, String> { todo!() }
fn _example() {
#[transition]
async fn try_primary(notif: Notification, bus: &mut Bus) -> Outcome<String, String> {
    let result = match notif.channel {
        NotificationChannel::Email => send_email(&notif).await,
        NotificationChannel::Slack => send_slack(&notif).await,
        NotificationChannel::Sms => send_sms(&notif).await,
    };

    match result {
        Outcome::Next(msg) => Outcome::next(msg),
        Outcome::Fault(_) => {
            // Store original channel for audit
            bus.insert(FailedChannel(notif.channel.clone()));

            // Fallback: Email -> Slack, Slack -> Email, SMS -> Email
            let fallback = Notification {
                channel: match notif.channel {
                    NotificationChannel::Email => NotificationChannel::Slack,
                    _ => NotificationChannel::Email,
                },
                ..notif
            };
            match fallback.channel {
                NotificationChannel::Email => send_email(&fallback).await,
                NotificationChannel::Slack => send_slack(&fallback).await,
                NotificationChannel::Sms => send_sms(&fallback).await,
            }
        }
        other => other,
    }
}

let resilient_notify = Axon::typed::<Notification, String>("resilient-notify")
    .then(try_primary);

#[derive(Debug, Clone)]
struct FailedChannel(NotificationChannel);
}
}

// docs/03_guides/cookbook_egress_patterns.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
use std::sync::atomic::{AtomicU32, AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct CircuitBreakerGuard<T> {
    failure_count: Arc<AtomicU32>,
    is_open: Arc<AtomicBool>,
    threshold: u32,
    _marker: std::marker::PhantomData<T>,
}

impl<T> CircuitBreakerGuard<T> {
    pub fn new(threshold: u32) -> Self {
        Self {
            failure_count: Arc::new(AtomicU32::new(0)),
            is_open: Arc::new(AtomicBool::new(false)),
            threshold,
            _marker: std::marker::PhantomData,
        }
    }

    pub fn record_failure(&self) {
        let count = self.failure_count.fetch_add(1, Ordering::Relaxed) + 1;
        if count >= self.threshold {
            self.is_open.store(true, Ordering::Relaxed);
        }
    }

    pub fn record_success(&self) {
        self.failure_count.store(0, Ordering::Relaxed);
        self.is_open.store(false, Ordering::Relaxed);
    }
}

#[async_trait]
impl<T: Send + Sync + 'static> Transition<T, T> for CircuitBreakerGuard<T> {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        input: T,
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<T, Self::Error> {
        if self.is_open.load(Ordering::Relaxed) {
            Outcome::fault("503 Service Unavailable: circuit breaker open".into())
        } else {
            Outcome::next(input)
        }
    }
}
}

// docs/03_guides/cookbook_egress_patterns.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WebhookPayload { pub url: String, pub secret: String, pub event_type: String, pub body: serde_json::Value }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DeliveryResult { pub status: u16, pub url: String, pub duration_ms: u64 }
#[derive(Clone)]
pub struct WebhookDelivery;
impl WebhookDelivery { pub fn new() -> Self { WebhookDelivery } }
#[async_trait]
impl ranvier::Transition<WebhookPayload, DeliveryResult> for WebhookDelivery {
    type Error = String;
    type Resources = ();
    async fn run(&self, _payload: WebhookPayload, _resources: &(), _bus: &mut ranvier::Bus) -> ranvier::Outcome<DeliveryResult, String> { todo!() }
}
fn _example() {
use ranvier::prelude::*;
use ranvier_audit::{AuditChain, AuditEvent};

// The AuditChain (hash-linked event log) is injected into the Bus
#[transition]
async fn audit_start(payload: WebhookPayload, bus: &mut Bus) -> Outcome<WebhookPayload, String> {
    let audit = bus.require::<AuditChain>().clone();
    audit.append(AuditEvent::new(
        uuid::Uuid::new_v4().to_string(),
        "system".into(),
        "webhook.attempt".into(),
        format!("url={}, event={}", payload.url, payload.event_type),
    )).await;
    Outcome::next(payload)
}

#[transition]
async fn audit_complete(result: DeliveryResult, bus: &mut Bus) -> Outcome<DeliveryResult, String> {
    let audit = bus.require::<AuditChain>().clone();
    audit.append(AuditEvent::new(
        uuid::Uuid::new_v4().to_string(),
        "system".into(),
        "webhook.delivered".into(),
        format!("url={}, status={}", result.url, result.status),
    )).await;
    Outcome::next(result)
}

let audited_webhook = Axon::typed::<WebhookPayload, String>("audited-webhook")
    .then(audit_start)
    .then(WebhookDelivery::new())
    .then(audit_complete);
}
}
