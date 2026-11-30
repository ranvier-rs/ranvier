// Generated from docs/03_guides/deprecation_workflow.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/deprecation_workflow.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
/// Legacy authentication trait.
///
/// # Deprecation
/// Use `ranvier_std::auth::Authenticator` instead.
/// This trait will be removed in v0.24.
#[deprecated(since = "0.22", note = "Use ranvier_std::auth::Authenticator instead")]
pub trait LegacyAuth {
    fn authenticate(&self, token: &str) -> bool;
}
}

// docs/03_guides/deprecation_workflow.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
/// # Deprecation
///
/// **Deprecated since v0.22**: This API will be removed in v0.24.
///
/// **Migration**: Use `ranvier_std::auth::Authenticator` instead:
///
/// ```rust
/// // Old (deprecated)
/// let auth = LegacyAuth::new();
/// auth.authenticate(&token);
///
/// // New (recommended)
/// use ranvier_std::auth::Authenticator;
/// let auth = Authenticator::new();
/// auth.verify(&token);
/// ```
#[deprecated(since = "0.22", note = "Use ranvier_std::auth::Authenticator")]
pub trait LegacyAuth { /* ... */ }
}

// docs/03_guides/deprecation_workflow.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
// v0.22: Deprecate old API
#[deprecated(since = "0.22", note = "Use new_function instead")]
pub fn old_function() -> i32 {
    new_function() // Delegate to new implementation
}

// v0.22: Introduce replacement
pub fn new_function() -> i32 {
    42
}

// v0.24: Remove deprecated API (not shown in code)
}

// docs/03_guides/deprecation_workflow.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
// v0.22: Deprecate
#[deprecated(since = "0.22", note = "Use calculate_optimized instead")]
pub fn calculate(input: i32) -> i32 {
    calculate_optimized(input)
}

// v0.22: New function
pub fn calculate_optimized(input: i32) -> i32 {
    input * 2 // Improved implementation
}

// v0.24: Remove calculate() entirely
}

// docs/03_guides/deprecation_workflow.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
// v0.22: Deprecate field
pub struct Config {
    #[deprecated(since = "0.22", note = "Use timeout_seconds instead")]
    pub timeout_ms: u64,
    pub timeout_seconds: u64,
}

impl Config {
    pub fn new(timeout_seconds: u64) -> Self {
        Self {
            #[allow(deprecated)]
            timeout_ms: timeout_seconds * 1000,
            timeout_seconds,
        }
    }
}
}

// docs/03_guides/deprecation_workflow.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
// v0.22: Mark entire module as deprecated
#[deprecated(since = "0.22", note = "Use ranvier_std::legacy module instead")]
pub mod legacy {
    // Old implementations
}
}
