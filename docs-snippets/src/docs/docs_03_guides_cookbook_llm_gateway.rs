// Generated from docs/03_guides/cookbook_llm_gateway.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_llm_gateway.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LlmRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub max_tokens: u32,
    pub temperature: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChatMessage {
    pub role: String,     // "system", "user", "assistant"
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmResponse {
    pub content: String,
    pub model: String,
    pub provider: String,
    pub usage: TokenUsage,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub total_tokens: u32,
}
}

// docs/03_guides/cookbook_llm_gateway.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct LlmRequest { pub model: String, pub messages: Vec<ChatMessage>, pub max_tokens: u32, pub temperature: f32 }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ChatMessage { pub role: String, pub content: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LlmResponse { pub content: String, pub model: String, pub provider: String, pub usage: TokenUsage }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TokenUsage { pub input_tokens: u32, pub output_tokens: u32, pub total_tokens: u32 }
pub struct AnthropicProvider {
    client: reqwest::Client,
    api_key: String,
}

impl AnthropicProvider {
    pub fn new(api_key: String) -> Self {
        Self {
            client: reqwest::Client::new(),
            api_key,
        }
    }
}

#[async_trait]
impl Transition<LlmRequest, LlmResponse> for AnthropicProvider {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        req: LlmRequest,
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<LlmResponse, Self::Error> {
        let messages: Vec<_> = req.messages.iter()
            .filter(|m| m.role != "system")
            .map(|m| serde_json::json!({"role": m.role, "content": m.content}))
            .collect();

        let system = req.messages.iter()
            .find(|m| m.role == "system")
            .map(|m| m.content.clone())
            .unwrap_or_default();

        let body = serde_json::json!({
            "model": req.model,
            "max_tokens": req.max_tokens,
            "system": system,
            "messages": messages,
        });

        let response = try_outcome!(
            self.client
                .post("https://api.anthropic.com/v1/messages")
                .header("x-api-key", &self.api_key)
                .header("anthropic-version", "2023-06-01")
                .json(&body)
                .send()
                .await
        );

        let json: serde_json::Value = try_outcome!(response.json().await);

        let content = json["content"][0]["text"].as_str()
            .unwrap_or("").to_string();

        Outcome::next(LlmResponse {
            content,
            model: req.model,
            provider: "anthropic".into(),
            usage: TokenUsage {
                input_tokens: json["usage"]["input_tokens"].as_u64().unwrap_or(0) as u32,
                output_tokens: json["usage"]["output_tokens"].as_u64().unwrap_or(0) as u32,
                total_tokens: (json["usage"]["input_tokens"].as_u64().unwrap_or(0)
                    + json["usage"]["output_tokens"].as_u64().unwrap_or(0)) as u32,
            },
        })
    }
}
}

// docs/03_guides/cookbook_llm_gateway.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct LlmRequest { pub model: String, pub messages: Vec<ChatMessage>, pub max_tokens: u32, pub temperature: f32 }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ChatMessage { pub role: String, pub content: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LlmResponse { pub content: String, pub model: String, pub provider: String, pub usage: TokenUsage }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TokenUsage { pub input_tokens: u32, pub output_tokens: u32, pub total_tokens: u32 }
#[derive(Clone)]
pub struct OpenAiProvider;
impl OpenAiProvider { pub fn new() -> Self { OpenAiProvider } }
#[async_trait::async_trait]
impl Transition<LlmRequest, LlmResponse> for OpenAiProvider {
    type Error = String;
    type Resources = ();
    async fn run(&self, _req: LlmRequest, _resources: &(), _bus: &mut Bus) -> Outcome<LlmResponse, String> { todo!() }
}
#[derive(Clone)]
pub struct AnthropicProvider;
impl AnthropicProvider { pub fn new(_api_key: String) -> Self { AnthropicProvider } }
#[async_trait::async_trait]
impl Transition<LlmRequest, LlmResponse> for AnthropicProvider {
    type Error = String;
    type Resources = ();
    async fn run(&self, _req: LlmRequest, _resources: &(), _bus: &mut Bus) -> Outcome<LlmResponse, String> { todo!() }
}
#[derive(Clone)]
pub struct TokenCountGuard<T>(std::marker::PhantomData<T>);
impl<T> TokenCountGuard<T> { pub fn with_limit(_max_tokens: u32) -> Self { TokenCountGuard(std::marker::PhantomData) } }
#[async_trait::async_trait]
impl Transition<LlmRequest, LlmRequest> for TokenCountGuard<LlmRequest> {
    type Error = String;
    type Resources = ();
    async fn run(&self, _req: LlmRequest, _resources: &(), _bus: &mut Bus) -> Outcome<LlmRequest, String> { todo!() }
}
fn _example() {
use ranvier::prelude::*;

#[derive(Debug, Clone)]
pub enum ProviderSelection {
    OpenAi,
    Anthropic,
    Auto,  // select by model name prefix
}

/// Bus type: controls which provider to use.
#[derive(Debug, Clone)]
pub struct ProviderConfig(pub ProviderSelection);

#[transition]
async fn route_provider(req: LlmRequest, bus: &mut Bus) -> Outcome<LlmResponse, String> {
    let config = bus.get_cloned::<ProviderConfig>()
        .map(|c| c.0)
        .unwrap_or(ProviderSelection::Auto);

    let provider = match config {
        ProviderSelection::OpenAi => ProviderSelection::OpenAi,
        ProviderSelection::Anthropic => ProviderSelection::Anthropic,
        ProviderSelection::Auto => {
            if req.model.starts_with("gpt") || req.model.starts_with("o") {
                ProviderSelection::OpenAi
            } else if req.model.starts_with("claude") {
                ProviderSelection::Anthropic
            } else {
                ProviderSelection::OpenAi  // default
            }
        }
    };

    match provider {
        ProviderSelection::OpenAi => {
            OpenAiProvider::new().run(req, &(), bus).await
        }
        ProviderSelection::Anthropic => {
            let key = try_outcome!(std::env::var("ANTHROPIC_API_KEY"), "ANTHROPIC_API_KEY not set");
            AnthropicProvider::new(key).run(req, &(), bus).await
        }
        _ => unreachable!(),
    }
}

let gateway_pipeline = Axon::typed::<LlmRequest, String>("llm-gateway")
    .then(route_provider);
}
}

// docs/03_guides/cookbook_llm_gateway.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct LlmRequest { pub model: String, pub messages: Vec<ChatMessage>, pub max_tokens: u32, pub temperature: f32 }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ChatMessage { pub role: String, pub content: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LlmResponse { pub content: String, pub model: String, pub provider: String, pub usage: TokenUsage }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TokenUsage { pub input_tokens: u32, pub output_tokens: u32, pub total_tokens: u32 }
use std::pin::Pin;

use async_trait::async_trait;
use futures_util::Stream;
use ranvier_core::prelude::*;
use ranvier_core::streaming::StreamingTransition;

#[derive(Clone)]
pub struct StreamingLlmProxy;

#[async_trait]
impl StreamingTransition<LlmRequest> for StreamingLlmProxy {
    type Item = String;       // SSE text chunks
    type Error = String;
    type Resources = ();

    async fn run_stream(
        &self,
        req: LlmRequest,
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Result<Pin<Box<dyn Stream<Item = Self::Item> + Send>>, Self::Error> {
        // Use reqwest to stream from the provider
        let client = reqwest::Client::new();
        let api_key = std::env::var("OPENAI_API_KEY")
            .map_err(|_| "OPENAI_API_KEY not set".to_string())?;

        let body = serde_json::json!({
            "model": req.model,
            "messages": req.messages.iter().map(|m| {
                serde_json::json!({"role": m.role, "content": m.content})
            }).collect::<Vec<_>>(),
            "max_tokens": req.max_tokens,
            "stream": true,
        });

        let mut response = client
            .post("https://api.openai.com/v1/chat/completions")
            .bearer_auth(&api_key)
            .json(&body)
            .send()
            .await
            .map_err(|e| e.to_string())?;

        // Each SSE text chunk from the provider becomes one stream item
        let stream = async_stream::stream! {
            while let Ok(Some(bytes)) = response.chunk().await {
                let text = String::from_utf8_lossy(&bytes).to_string();

                // Parse SSE data lines
                for line in text.lines() {
                    if let Some(data) = line.strip_prefix("data: ") {
                        if data == "[DONE]" { break; }
                        if let Ok(json) = serde_json::from_str::<serde_json::Value>(data) {
                            if let Some(content) = json["choices"][0]["delta"]["content"].as_str() {
                                yield content.to_string();
                            }
                        }
                    }
                }
            }
        };

        Ok(Box::pin(stream))
    }
}
}

// docs/03_guides/cookbook_llm_gateway.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::StreamingAxon;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct LlmRequest { pub model: String, pub messages: Vec<ChatMessage>, pub max_tokens: u32, pub temperature: f32 }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ChatMessage { pub role: String, pub content: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LlmResponse { pub content: String, pub model: String, pub provider: String, pub usage: TokenUsage }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TokenUsage { pub input_tokens: u32, pub output_tokens: u32, pub total_tokens: u32 }
fn streaming_gateway_pipeline() -> StreamingAxon<LlmRequest, LlmRequest, String, String, ()> { todo!() }
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::prelude::*;

Ranvier::http()
    .post_sse_typed("/api/chat/stream", streaming_gateway_pipeline())
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_llm_gateway.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct LlmRequest { pub model: String, pub messages: Vec<ChatMessage>, pub max_tokens: u32, pub temperature: f32 }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ChatMessage { pub role: String, pub content: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LlmResponse { pub content: String, pub model: String, pub provider: String, pub usage: TokenUsage }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TokenUsage { pub input_tokens: u32, pub output_tokens: u32, pub total_tokens: u32 }
#[derive(Clone)]
pub struct OpenAiProvider;
impl OpenAiProvider { pub fn new() -> Self { OpenAiProvider } }
#[async_trait::async_trait]
impl Transition<LlmRequest, LlmResponse> for OpenAiProvider {
    type Error = String;
    type Resources = ();
    async fn run(&self, _req: LlmRequest, _resources: &(), _bus: &mut Bus) -> Outcome<LlmResponse, String> { todo!() }
}
#[derive(Clone)]
pub struct AnthropicProvider;
impl AnthropicProvider { pub fn new(_api_key: String) -> Self { AnthropicProvider } }
#[async_trait::async_trait]
impl Transition<LlmRequest, LlmResponse> for AnthropicProvider {
    type Error = String;
    type Resources = ();
    async fn run(&self, _req: LlmRequest, _resources: &(), _bus: &mut Bus) -> Outcome<LlmResponse, String> { todo!() }
}
#[derive(Clone)]
pub struct TokenCountGuard<T>(std::marker::PhantomData<T>);
impl<T> TokenCountGuard<T> { pub fn with_limit(_max_tokens: u32) -> Self { TokenCountGuard(std::marker::PhantomData) } }
#[async_trait::async_trait]
impl Transition<LlmRequest, LlmRequest> for TokenCountGuard<LlmRequest> {
    type Error = String;
    type Resources = ();
    async fn run(&self, _req: LlmRequest, _resources: &(), _bus: &mut Bus) -> Outcome<LlmRequest, String> { todo!() }
}
fn _example() {
#[transition]
async fn try_primary_then_fallback(req: LlmRequest, bus: &mut Bus) -> Outcome<LlmResponse, String> {
    // Try primary (based on model name)
    let primary_result = if req.model.starts_with("claude") {
        let key = std::env::var("ANTHROPIC_API_KEY").unwrap_or_default();
        AnthropicProvider::new(key).run(req.clone(), &(), bus).await
    } else {
        OpenAiProvider::new().run(req.clone(), &(), bus).await
    };

    match primary_result {
        Outcome::Next(resp) => Outcome::next(resp),
        Outcome::Fault(err) => {
            tracing::warn!(error = %err, "primary provider failed, trying fallback");

            // Fallback: remap model for the other provider
            let fallback_req = LlmRequest {
                model: if req.model.starts_with("claude") {
                    "gpt-4o".into()
                } else {
                    "claude-sonnet-4-5-20250929".into()
                },
                ..req
            };

            if fallback_req.model.starts_with("gpt") {
                OpenAiProvider::new().run(fallback_req, &(), bus).await
            } else {
                let key = std::env::var("ANTHROPIC_API_KEY").unwrap_or_default();
                AnthropicProvider::new(key).run(fallback_req, &(), bus).await
            }
        }
        other => other,
    }
}

let failover_pipeline = Axon::typed::<LlmRequest, String>("llm-failover")
    .then(try_primary_then_fallback);
}
}

// docs/03_guides/cookbook_llm_gateway.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone)]
pub struct TenantContext { pub tenant_id: String }
mod page {
use ranvier::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct LlmRequest { pub model: String, pub messages: Vec<ChatMessage>, pub max_tokens: u32, pub temperature: f32 }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ChatMessage { pub role: String, pub content: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LlmResponse { pub content: String, pub model: String, pub provider: String, pub usage: TokenUsage }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TokenUsage { pub input_tokens: u32, pub output_tokens: u32, pub total_tokens: u32 }
#[derive(Clone)]
pub struct OpenAiProvider;
impl OpenAiProvider { pub fn new() -> Self { OpenAiProvider } }
#[async_trait::async_trait]
impl Transition<LlmRequest, LlmResponse> for OpenAiProvider {
    type Error = String;
    type Resources = ();
    async fn run(&self, _req: LlmRequest, _resources: &(), _bus: &mut Bus) -> Outcome<LlmResponse, String> { todo!() }
}
#[derive(Clone)]
pub struct AnthropicProvider;
impl AnthropicProvider { pub fn new(_api_key: String) -> Self { AnthropicProvider } }
#[async_trait::async_trait]
impl Transition<LlmRequest, LlmResponse> for AnthropicProvider {
    type Error = String;
    type Resources = ();
    async fn run(&self, _req: LlmRequest, _resources: &(), _bus: &mut Bus) -> Outcome<LlmResponse, String> { todo!() }
}
#[derive(Clone)]
pub struct TokenCountGuard<T>(std::marker::PhantomData<T>);
impl<T> TokenCountGuard<T> { pub fn with_limit(_max_tokens: u32) -> Self { TokenCountGuard(std::marker::PhantomData) } }
#[async_trait::async_trait]
impl Transition<LlmRequest, LlmRequest> for TokenCountGuard<LlmRequest> {
    type Error = String;
    type Resources = ();
    async fn run(&self, _req: LlmRequest, _resources: &(), _bus: &mut Bus) -> Outcome<LlmRequest, String> { todo!() }
}
fn _example() {
use ranvier_audit::{AuditChain, AuditEvent};

#[transition]
async fn call_and_audit(req: LlmRequest, bus: &mut Bus) -> Outcome<LlmResponse, String> {
    let result = OpenAiProvider::new().run(req, &(), bus).await;

    if let Outcome::Next(ref resp) = result {
        if let Ok(audit) = bus.get_cloned::<AuditChain>() {
            let tenant = bus.get_cloned::<super::TenantContext>()
                .map(|t| t.tenant_id)
                .unwrap_or_else(|_| "unknown".into());

            audit.append(AuditEvent::new(
                uuid::Uuid::new_v4().to_string(),
                tenant,
                "llm.call".into(),
                format!(
                    "provider={}, model={}, tokens={}",
                    resp.provider, resp.model, resp.usage.total_tokens
                ),
            )).await;
        }
    }

    result
}

let audited_gateway = Axon::typed::<LlmRequest, String>("audited-llm")
    .then(TokenCountGuard::with_limit(128_000))
    .then(call_and_audit);
}
}
}

// docs/03_guides/cookbook_llm_gateway.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::StreamingAxon;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct LlmRequest { pub model: String, pub messages: Vec<ChatMessage>, pub max_tokens: u32, pub temperature: f32 }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ChatMessage { pub role: String, pub content: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LlmResponse { pub content: String, pub model: String, pub provider: String, pub usage: TokenUsage }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TokenUsage { pub input_tokens: u32, pub output_tokens: u32, pub total_tokens: u32 }
#[derive(Clone)]
pub struct OpenAiProvider;
impl OpenAiProvider { pub fn new() -> Self { OpenAiProvider } }
#[async_trait::async_trait]
impl Transition<LlmRequest, LlmResponse> for OpenAiProvider {
    type Error = String;
    type Resources = ();
    async fn run(&self, _req: LlmRequest, _resources: &(), _bus: &mut Bus) -> Outcome<LlmResponse, String> { todo!() }
}
#[derive(Clone)]
pub struct AnthropicProvider;
impl AnthropicProvider { pub fn new(_api_key: String) -> Self { AnthropicProvider } }
#[async_trait::async_trait]
impl Transition<LlmRequest, LlmResponse> for AnthropicProvider {
    type Error = String;
    type Resources = ();
    async fn run(&self, _req: LlmRequest, _resources: &(), _bus: &mut Bus) -> Outcome<LlmResponse, String> { todo!() }
}
#[derive(Clone)]
pub struct TokenCountGuard<T>(std::marker::PhantomData<T>);
impl<T> TokenCountGuard<T> { pub fn with_limit(_max_tokens: u32) -> Self { TokenCountGuard(std::marker::PhantomData) } }
#[async_trait::async_trait]
impl Transition<LlmRequest, LlmRequest> for TokenCountGuard<LlmRequest> {
    type Error = String;
    type Resources = ();
    async fn run(&self, _req: LlmRequest, _resources: &(), _bus: &mut Bus) -> Outcome<LlmRequest, String> { todo!() }
}
fn streaming_gateway_pipeline() -> StreamingAxon<LlmRequest, LlmRequest, String, String, ()> { todo!() }
use ranvier::prelude::*;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    Ranvier::http()
        .bind("0.0.0.0:8080")
        .guard(RequestIdGuard::<()>::new())
        .guard(AccessLogGuard::<()>::new())
        .guard(CorsGuard::<()>::permissive())
        .guard(AuthGuard::<()>::bearer(vec![
            std::env::var("GATEWAY_API_KEY")?,
        ]))
        .guard(RateLimitGuard::<()>::new(60, 60_000))  // 60 req/min
        // Synchronous completion
        .post_typed_json_out("/api/chat", gateway_pipeline())
        // SSE streaming
        .post_sse_typed("/api/chat/stream", streaming_gateway_pipeline())
        .run(())
        .await?;

    Ok(())
}

#[transition]
async fn route_by_model(req: LlmRequest, bus: &mut Bus) -> Outcome<LlmResponse, String> {
    // Auto-route by model name
    if req.model.starts_with("claude") {
        let key = std::env::var("ANTHROPIC_API_KEY").unwrap_or_default();
        AnthropicProvider::new(key).run(req, &(), bus).await
    } else {
        OpenAiProvider::new().run(req, &(), bus).await
    }
}

fn gateway_pipeline() -> Axon<LlmRequest, LlmResponse, String, ()> {
    Axon::typed::<LlmRequest, String>("llm-gateway")
        .then(TokenCountGuard::with_limit(128_000))
        .then(route_by_model)
}
}
