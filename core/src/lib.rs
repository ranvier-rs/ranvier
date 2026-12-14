/// Crate version, set at compile time from Cargo.toml.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Implementation support for Ranvier procedural macro expansions.
///
/// This module is public only because proc-macro output is compiled in the
/// consumer crate. It is Experimental and not an application API.
#[doc(hidden)]
pub mod __macro_support {
    pub use async_trait::async_trait;
    pub use futures_core;
    pub use serde_json;

    #[cfg(feature = "schema")]
    pub use schemars;

    /// Stand-in for `schemars` when the `schema` feature is disabled, so that
    /// `#[transition(schema)]` fails with an actionable message instead of an
    /// unresolved `schemars` path in generated code.
    #[cfg(not(feature = "schema"))]
    pub mod schemars {
        pub use crate::__ranvier_schema_feature_disabled as schema_for;
    }
}

/// Expansion target of `schema_for!` when the `schema` feature is disabled.
#[cfg(not(feature = "schema"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __ranvier_schema_feature_disabled {
    ($($tokens:tt)*) => {
        ::core::compile_error!(
            "`#[transition(schema)]` requires the `schema` feature: enable `ranvier/schema` when using the `ranvier` facade, or `ranvier-core/schema` with a direct `ranvier-core` dependency"
        )
    };
}

pub mod bus;
pub mod cancellation;
pub mod cluster;
pub mod config;
pub mod debug;
pub mod error;
pub mod event;
pub mod iam;
pub mod metadata;
pub mod never;
pub mod outcome;
pub mod policy;
pub mod runtime_policy;
pub mod saga;
pub mod schematic;
pub mod static_gen;
pub mod synapse;
pub mod telemetry;
pub mod tenant;
pub mod timeline;
pub mod timestamp;
pub mod transition;

#[cfg(feature = "streaming")]
pub mod streaming;

// NOTE: service module moved to ranvier-http (Discussion 190: Protocol-agnostic Core)
// For Ingress adapters, use: ranvier_http

// Static generation exports
#[allow(deprecated)]
pub use static_gen::{
    StaticAxon, StaticBuildConfig, StaticBuildResult, StaticManifest, StaticNode, StaticStateEntry,
    read_json_file, write_json_file,
};

// Prelude module for convenient imports
pub mod prelude {
    pub use crate::bus::{Bus, BusAccessError, BusAccessPolicy, BusTypeRef};
    pub use crate::cancellation::{CancellationContext, CancellationReason, CancellationToken};
    pub use crate::config::{
        ConfigError, InspectorConfig, LogFormat, LoggingConfig, OtlpProtocol, RanvierConfig,
        ResolvedConfigError, ResolvedRuntimeConfig, ServerConfig, TelemetryConfig, TlsConfig,
    };
    pub use crate::debug::{DebugControl, DebugState};
    pub use crate::error::{RanvierError, TransitionErrorContext};
    pub use crate::event::{DeadLetter, DlqPolicy, DlqReader, DlqSink, EventSink, EventSource};
    pub use crate::iam::{
        AuthContext, AuthScheme, IamError, IamHandle, IamIdentity, IamPolicy, IamToken, IamVerifier,
    };
    pub use crate::metadata::StepMetadata;
    pub use crate::never::Never;
    pub use crate::outcome::{BranchId, NodeId, Outcome};
    pub use crate::policy::{DynamicPolicy, PolicyRegistry};
    pub use crate::runtime_policy::{RuntimeProfile, StartupPolicyStatus};
    pub use crate::saga::{SagaCompensationRegistry, SagaPolicy, SagaStack, SagaTask};
    pub use crate::schematic::{Edge, EdgeType, Node, NodeKind, SchemaMigrationMapper, Schematic};
    pub use crate::tenant::{IsolationPolicy, TenantExtractor, TenantId, TenantResolver};
    pub use crate::timeline::{Timeline, TimelineEvent};
    pub use crate::transition::Transition;

    // Macros re-exported for convenient access via `use ranvier_core::prelude::*`
    pub use crate::try_outcome;
}

// Legacy modules removed/deprecated
// pub mod module;
// pub mod circuit;
// pub mod service; // Moved to ranvier-http

pub use bus::{Bus, BusAccessError, BusAccessPolicy, BusTypeRef};
pub use cancellation::{CancellationContext, CancellationReason, CancellationToken};
#[allow(deprecated)]
pub use cluster::{ClusterBus, ClusterError, DistributedLock};
pub use never::Never;
pub use outcome::Outcome;
pub use schematic::Schematic;
pub use timeline::{Timeline, TimelineEvent};
pub use transition::Transition;

/// Convert a fallible expression into an `Outcome` early-return inside a `#[transition]`.
///
/// `try_outcome!(expr)` evaluates `expr` (which must return `Result<T, E>` where `E: Display`).
/// On `Ok(v)` the macro yields `v`; on `Err(e)` it returns `Outcome::Fault(e.to_string())`.
///
/// An optional context string can be provided for error messages:
///
/// ```rust,ignore
/// let rows = try_outcome!(db_query.await, "DB error");
/// // On error produces Outcome::Fault("DB error: <original error>")
/// ```
///
/// # Examples
///
/// ```rust,ignore
/// use ranvier_core::prelude::*;
///
/// #[transition]
/// async fn my_transition(input: String) -> Outcome<i32, String> {
///     let parsed = try_outcome!(input.parse::<i32>(), "parse failed");
///     Outcome::Next(parsed * 2)
/// }
/// ```
#[macro_export]
macro_rules! try_outcome {
    ($expr:expr) => {
        match $expr {
            Ok(val) => val,
            Err(e) => return $crate::outcome::Outcome::Fault(e.to_string()),
        }
    };
    ($expr:expr, $ctx:expr) => {
        match $expr {
            Ok(val) => val,
            Err(e) => return $crate::outcome::Outcome::Fault(format!("{}: {}", $ctx, e)),
        }
    };
}

/// Build a `Bus` with optional resource inserts in one expression.
///
/// This macro is a helper for repetitive example/test wiring and does not
/// change Bus boundary semantics: resources remain explicit values.
#[macro_export]
macro_rules! ranvier_bus {
    () => {{
        $crate::bus::Bus::new()
    }};
    ($($resource:expr),+ $(,)?) => {{
        let mut __ranvier_bus = $crate::bus::Bus::new();
        $(
            __ranvier_bus.insert($resource);
        )+
        __ranvier_bus
    }};
}

#[cfg(test)]
mod macro_tests {
    #[test]
    fn ranvier_bus_macro_creates_empty_bus() {
        let bus = crate::ranvier_bus!();
        assert!(bus.is_empty());
    }

    #[test]
    fn ranvier_bus_macro_inserts_multiple_resources() {
        let bus = crate::ranvier_bus!(42i32, String::from("value"));
        assert_eq!(*bus.read::<i32>().unwrap(), 42);
        assert_eq!(bus.read::<String>().unwrap(), "value");
    }
}
