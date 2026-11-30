// Generated from docs/03_guides/cookbook_llm_gateway_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_llm_gateway_ko.md block 01: same code as docs/03_guides/cookbook_llm_gateway.md block 01

// docs/03_guides/cookbook_llm_gateway_ko.md block 03: same code as docs/03_guides/cookbook_llm_gateway.md block 03

// docs/03_guides/cookbook_llm_gateway_ko.md block 04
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
    Auto,  // 모델 이름 접두사로 자동 선택
}

/// Bus 타입: 어떤 프로바이더를 사용할지 제어.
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

// docs/03_guides/cookbook_llm_gateway_ko.md block 07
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
            .map_err(|_| "OPENAI_API_KEY 미설정".to_string())?;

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

// docs/03_guides/cookbook_llm_gateway_ko.md block 08: same code as docs/03_guides/cookbook_llm_gateway.md block 08

// docs/03_guides/cookbook_llm_gateway_ko.md block 09: same code as docs/03_guides/cookbook_llm_gateway.md block 09

// docs/03_guides/cookbook_llm_gateway_ko.md block 10: same code as docs/03_guides/cookbook_llm_gateway.md block 10

// docs/03_guides/cookbook_llm_gateway_ko.md block 11: same code as docs/03_guides/cookbook_llm_gateway.md block 11
