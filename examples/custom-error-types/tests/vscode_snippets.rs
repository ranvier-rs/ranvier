// Generated from vscode/snippets/rust.json and the Toolbox templates by vscode/scripts/extract-snippet-fixture.ts. Do not edit.
// Custom Error Type
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_40_custom_error_type {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use serde::{Serialize, Deserialize};
use thiserror::Error;

#[derive(Debug, Clone, Error, Serialize, Deserialize)]
enum AppError {
    #[error("validation failed: {0}")]
    Validation(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("internal error: {0}")]
    Internal(String),
}
}

// Transition with Custom Error
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_41_transition_with_custom_error {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier_core::prelude::*;
use async_trait::async_trait;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, thiserror::Error)]
enum AppError {
    #[error("validation failed: {0}")]
    Validation(String),
}
#[derive(Clone)]
struct Input;
impl Input {
    fn is_valid(&self) -> bool { true }
}
#[derive(Clone)]
struct Output;
impl From<Input> for Output {
    fn from(_: Input) -> Self { Output }
}
#[derive(Clone)]
struct MyStep;
#[async_trait]
impl Transition<Input, Output> for MyStep {
    type Error = AppError;
    type Resources = ();

    async fn run(
        &self,
        input: Input,
        _res: &(),
        _bus: &mut Bus,
    ) -> Outcome<Output, AppError> {
        if !input.is_valid() {
            return Outcome::Fault(AppError::Validation(
                "Invalid input".into(),
            ));
        }
        Outcome::Next(input.into())
    }
}
}

// Error Conversion
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_42_error_conversion {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
#[derive(Debug)]
enum AppError {
    Validation(String),
    Internal(String),
}
impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        AppError::Internal(err.to_string())
    }
}

impl From<serde_json::Error> for AppError {
    fn from(err: serde_json::Error) -> Self {
        AppError::Validation(err.to_string())
    }
}
}
