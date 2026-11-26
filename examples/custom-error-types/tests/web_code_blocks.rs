// Generated from public web strings by web/scripts/extract-code-blocks-fixture.mjs. Do not edit.
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod getting_started_errors_en {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use serde::{Deserialize, Serialize};
use thiserror::Error;
#[derive(Debug, Error, Serialize, Deserialize)]
enum AppError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("validation: {0}")]
    Validation(String),
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod getting_started_errors_ko {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use serde::{Deserialize, Serialize};
use thiserror::Error;
#[derive(Debug, Error, Serialize, Deserialize)]
enum AppError {
    #[error("찾을 수 없음: {0}")]
    NotFound(String),
    #[error("검증 실패: {0}")]
    Validation(String),
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_errors_en {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use serde::{Deserialize, Serialize};
use thiserror::Error;
#[derive(Debug, Error, Serialize, Deserialize)]
enum OrderError {
    #[error("item not found: {0}")]
    ItemNotFound(String),
    #[error("payment declined: {0}")]
    PaymentDeclined(String),
    #[error("branch payload could not be encoded")]
    EncodingFailed,
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_errors_ko {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use serde::{Deserialize, Serialize};
use thiserror::Error;
#[derive(Debug, Error, Serialize, Deserialize)]
enum OrderError {
    #[error("찾을 수 없음: {0}")]
    ItemNotFound(String),
    #[error("결제 거절: {0}")]
    PaymentDeclined(String),
    #[error("분기 payload를 인코딩할 수 없습니다")]
    EncodingFailed,
}
}
