//! Cross-crate integration tests for M240-M242 deliverables.
//!
//! These tests verify that features from different crates work correctly when
//! combined in realistic pipelines. Each test crosses at least two crate
//! boundaries to prove integration integrity.

// `ranvier-compliance` is deprecated since 0.53.0; this test keeps covering it until removal.
#![allow(deprecated)]

use async_trait::async_trait;
use ranvier::guard::{AuthGuard, AuthorizationHeader};
use ranvier_audit::{AuditChain, AuditEvent, AuditLogger, InMemoryAuditSink};
use ranvier_compliance::Sensitive;
use ranvier_core::bus::Bus;
use ranvier_core::config::RanvierConfig;
use ranvier_core::iam::{IamIdentity, IamPolicy};
use ranvier_core::outcome::Outcome;
use ranvier_core::transition::Transition;
use ranvier_runtime::Axon;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

// Local integration fixtures must assert durability and cleanup independently.
fn local_result<T>(
    report: ranvier_runtime::ExecutionReport<Outcome<T, String>>,
) -> Outcome<T, String> {
    assert!(report.cleanup().is_none_or(|cleanup| cleanup.is_complete()));
    match report {
        ranvier_runtime::ExecutionReport::Unpersisted { result, .. } => result,
        _ => panic!("Local integration fixture unexpectedly used persistence"),
    }
}

// ── Test domain types ──────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UserRequest {
    user_id: String,
    email: String,
    action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AuditedResult {
    success: bool,
    message: String,
}

// ── Test transitions ───────────────────────────────────────────────────────

/// Transition that logs audit events using Bus-injected AuditLogger.
/// Crosses: ranvier-runtime × ranvier-audit × ranvier-core (Bus)
#[derive(Clone)]
struct AuditingTransition;

#[async_trait]
impl Transition<UserRequest, AuditedResult> for AuditingTransition {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        input: UserRequest,
        _resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<AuditedResult, String> {
        let Some(logger) = bus.read::<Arc<AuditLogger<InMemoryAuditSink>>>().cloned() else {
            return Outcome::Fault("Required audit capability missing".into());
        };
        let event = AuditEvent::new(
            format!("evt-{}-{}", input.user_id, input.action),
            input.user_id.clone(),
            input.action.clone(),
            "test-resource".into(),
        );
        if logger.log(event).await.is_err() {
            return Outcome::Fault("Audit operation failed".into());
        }
        Outcome::Next(AuditedResult {
            success: true,
            message: format!("{} completed", input.action),
        })
    }
}

/// Transition that needs the identity AuthGuard put on the Bus.
/// Crosses: ranvier-runtime × ranvier-http (guard) × ranvier-core (Bus)
#[derive(Clone)]
struct IdentityVerifier;

#[async_trait]
impl Transition<UserRequest, UserRequest> for IdentityVerifier {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        input: UserRequest,
        _resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<UserRequest, String> {
        // Verify the identity was written by AuthGuard
        let has_entry = bus.read::<IamIdentity>().is_some();
        if !has_entry {
            return Outcome::Fault("Required identity missing".into());
        }
        bus.insert("identity_verified".to_string());
        Outcome::Next(input)
    }
}

// ── Integration tests ──────────────────────────────────────────────────────

/// Test: AuditLogger (ranvier-audit) integrated with Axon pipeline (ranvier-runtime)
/// via Bus injection (ranvier-core).
///
/// Crosses: audit × runtime × core
#[tokio::test]
async fn test_audit_pipeline_integration() {
    let sink = InMemoryAuditSink::new();
    let logger = Arc::new(AuditLogger::new(sink.clone()));

    let axon =
        Axon::<UserRequest, UserRequest, String>::new("AuditPipeline").then(AuditingTransition);

    let mut bus = Bus::new();
    bus.insert(logger.clone());

    let input = UserRequest {
        user_id: "user-1".into(),
        email: "test@example.com".into(),
        action: "CREATE".into(),
    };

    let result = axon.execute(input, &(), &mut bus).await;
    assert!(
        matches!(local_result(result), Outcome::Next(value) if value.success && value.message == "CREATE completed")
    );

    // Verify audit event was recorded
    let events = sink.get_events().await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].actor, "user-1");
    assert_eq!(events[0].action, "CREATE");
}

/// Test: Sensitive<T> (ranvier-compliance) preserves data through serialization
/// while redacting in Debug/Display, combined with AuditEvent metadata.
///
/// Crosses: compliance × audit
#[tokio::test]
async fn test_compliance_audit_redaction() {
    let email = Sensitive::new("jane@example.com".to_string());

    // Display/Debug should show [REDACTED]
    let display_output = format!("{email}");
    assert!(display_output.contains("[REDACTED]") || display_output.contains("REDACTED"));

    // Serialize should preserve actual value
    let json = serde_json::to_string(&email).unwrap();
    assert!(json.contains("jane@example.com"));

    // Create audit event with Sensitive data — must use expose() for the actor field
    let event = AuditEvent::new(
        "evt-compliance".into(),
        email.expose().clone(), // Explicit unwrap for authorized access
        "READ".into(),
        "user-profile".into(),
    )
    .with_metadata("email_redacted", format!("{email}"));

    // Verify: event actor has real value (authorized), metadata has redacted form
    assert_eq!(event.actor, "jane@example.com");
    let meta_val = event.metadata.get("email_redacted").unwrap();
    assert!(meta_val.as_str().unwrap().contains("REDACTED"));
}

/// Test: AuditChain hash integrity (ranvier-audit) persists across multiple events
/// with hash chain verification.
///
/// Crosses: audit (chain) × core (types)
#[tokio::test]
async fn test_audit_chain_integrity() {
    let chain = AuditChain::new();

    // Append 5 events
    for i in 0..5 {
        let event = AuditEvent::new(
            format!("chain-evt-{i}"),
            "system".into(),
            "TRANSITION".into(),
            format!("node-{i}"),
        );
        chain.append(event).await;
    }

    assert_eq!(chain.len().await, 5);

    // Chain should verify successfully
    chain
        .verify()
        .await
        .expect("Chain integrity should be valid");

    // Verify events are linked
    let events = chain.events().await;
    assert!(events[0].prev_hash.is_none()); // First event has no predecessor
    for (i, event) in events.iter().enumerate().take(5).skip(1) {
        assert!(event.prev_hash.is_some(), "Event {i} should have prev_hash");
    }
}

/// Test: AuthGuard (ranvier-http) writes the identity to the Bus, where the
/// next transition of the same Axon reads it.
///
/// Crosses: guard (AuthGuard) × runtime (Axon) × core (Bus)
#[tokio::test]
async fn test_auth_guard_pipeline() {
    let axon = Axon::<UserRequest, UserRequest, String>::new("AuthPipeline")
        .then(AuthGuard::bearer(vec!["secret".into()]))
        .then(IdentityVerifier);
    let input = UserRequest {
        user_id: "user-2".into(),
        email: "test@example.com".into(),
        action: "LIST".into(),
    };

    let mut bus = Bus::new();
    bus.insert(AuthorizationHeader("Bearer secret".into()));
    let result = axon.execute(input.clone(), &(), &mut bus).await;
    assert!(matches!(local_result(result), Outcome::Next(_)));
    let verified = bus.read::<String>().cloned();
    assert_eq!(verified.as_deref(), Some("identity_verified"));

    // Without a credential the chain stops at the guard.
    let mut bus = Bus::new();
    let result = axon.execute(input, &(), &mut bus).await;
    assert!(matches!(local_result(result), Outcome::Fault(error) if error.starts_with("401")));
    assert!(bus.read::<IamIdentity>().is_none());
}

/// Test: AuthGuard enforces its policy in pipeline context.
///
/// Crosses: guard × runtime × core (IAM)
#[tokio::test]
async fn test_auth_guard_policy_in_pipeline() {
    let axon = Axon::<UserRequest, UserRequest, String>::new("PolicyPipeline").then(
        AuthGuard::bearer(vec!["secret".into()])
            .with_policy(IamPolicy::RequireRole("admin".into())),
    );
    let mut bus = Bus::new();
    bus.insert(AuthorizationHeader("Bearer secret".into()));
    let input = UserRequest {
        user_id: "user-3".into(),
        email: "admin@example.com".into(),
        action: "LOGIN".into(),
    };
    let result = axon.execute(input, &(), &mut bus).await;
    assert!(matches!(local_result(result), Outcome::Fault(error) if error.starts_with("403")));
}

/// Test: OpenApiGenerator (ranvier-openapi) with SecurityScheme and ProblemDetail
/// produces valid JSON document with cross-referencing components.
///
/// Crosses: openapi × http (HttpRouteDescriptor) × core (types)
#[cfg(feature = "http")]
#[test]
fn test_openapi_security_and_problem_detail_combined() {
    use http::Method;
    use ranvier_http::HttpRouteDescriptor;

    let doc = ranvier_openapi::OpenApiGenerator::from_descriptors(vec![
        HttpRouteDescriptor::new(Method::GET, "/api/users"),
        HttpRouteDescriptor::new(Method::POST, "/api/users"),
    ])
    .with_bearer_auth()
    .with_problem_detail_errors()
    .build();

    // Serialize to JSON and parse back
    let json = serde_json::to_string_pretty(&doc).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();

    // SecurityScheme should exist
    let schemes = &parsed["components"]["securitySchemes"];
    assert!(schemes["bearerAuth"].is_object());
    assert_eq!(schemes["bearerAuth"]["scheme"], "bearer");

    // ProblemDetail schema should exist
    let schemas = &parsed["components"]["schemas"];
    assert!(schemas["ProblemDetail"].is_object());
    assert!(schemas["ProblemDetail"]["properties"]["status"].is_object());

    // Both routes should have error responses
    let users_get = &parsed["paths"]["/api/users"]["get"];
    assert!(users_get["responses"]["400"].is_object());
    assert!(users_get["responses"]["500"].is_object());

    let users_post = &parsed["paths"]["/api/users"]["post"];
    assert!(users_post["responses"]["400"].is_object());
    assert!(users_post["responses"]["500"].is_object());
}

/// Test: TelemetryConfig (ranvier-core) with init_telemetry() is a no-op when
/// no endpoint is set, and RanvierConfig defaults are sane.
///
/// Crosses: core (config) — validates config system coherence
#[test]
fn test_config_telemetry_default_no_op() {
    let config = RanvierConfig::default();

    // Telemetry should have sane defaults
    assert!(config.telemetry.otlp_endpoint.is_none());
    assert_eq!(config.telemetry.service_name, "ranvier");
    assert!((config.telemetry.sample_ratio - 1.0).abs() < f64::EPSILON);

    // init_telemetry should not panic when no endpoint is set
    config.init_telemetry();
}

/// Test: Full pipeline combining AuthGuard + AuditLogger + Compliance types
/// in a single Axon execution.
///
/// Crosses: guard × audit × compliance × runtime × core
#[tokio::test]
async fn test_full_operations_pipeline() {
    // Setup audit logger
    let sink = InMemoryAuditSink::new();
    let logger = Arc::new(AuditLogger::new(sink.clone()));

    // Build pipeline: AuthGuard → AuditingTransition
    let axon = Axon::<UserRequest, UserRequest, String>::new("FullOpsPipeline")
        .then(AuthGuard::bearer(vec!["secret".into()]))
        .then(AuditingTransition);

    // Prepare Bus with the credential and the audit logger
    let mut bus = Bus::new();
    bus.insert(AuthorizationHeader("Bearer secret".into()));
    bus.insert(logger.clone());

    let input = UserRequest {
        user_id: "operator-1".into(),
        email: "ops@example.com".into(),
        action: "UPDATE".into(),
    };

    let result = axon.execute(input, &(), &mut bus).await;
    assert!(matches!(local_result(result), Outcome::Next(_)));

    // Verify the identity was written
    let identity = bus.read::<IamIdentity>().unwrap();
    assert_eq!(identity.subject, "bearer-authenticated");

    // Verify audit event was recorded
    let events = sink.get_events().await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].actor, "operator-1");
    assert_eq!(events[0].action, "UPDATE");
}

/// Test: InMemoryAuditSink query with AuditQuery filters works across multiple
/// events from different Axon executions.
///
/// Crosses: audit (query) × runtime × core
#[tokio::test]
async fn test_audit_query_across_executions() {
    let sink = InMemoryAuditSink::new();
    let logger = Arc::new(AuditLogger::new(sink.clone()));

    let axon =
        Axon::<UserRequest, UserRequest, String>::new("QueryPipeline").then(AuditingTransition);

    // Execute multiple actions
    let actions = vec![
        ("admin", "CREATE"),
        ("admin", "UPDATE"),
        ("viewer", "READ"),
        ("admin", "DELETE"),
    ];

    for (user, action) in &actions {
        let mut bus = Bus::new();
        bus.insert(logger.clone());
        let input = UserRequest {
            user_id: user.to_string(),
            email: format!("{user}@example.com"),
            action: action.to_string(),
        };
        let report = axon.execute(input, &(), &mut bus).await;
        assert!(matches!(local_result(report), Outcome::Next(_)));
    }

    // Verify all events recorded
    assert_eq!(sink.get_events().await.len(), 4);

    // Query by actor
    use ranvier_audit::AuditQuery;
    let query = AuditQuery::new().actor("admin");
    let admin_events = logger.query(&query).await.unwrap();
    assert_eq!(admin_events.len(), 3); // CREATE, UPDATE, DELETE

    // Query by action
    let query = AuditQuery::new().action("READ");
    let read_events = logger.query(&query).await.unwrap();
    assert_eq!(read_events.len(), 1);
    assert_eq!(read_events[0].actor, "viewer");
}

#[tokio::test]
async fn missing_operating_capabilities_fail_closed() {
    let input = UserRequest {
        user_id: "private-user".into(),
        email: "private@email".into(),
        action: "CREATE".into(),
    };
    let audit =
        Axon::<UserRequest, UserRequest, String>::new("missing-audit").then(AuditingTransition);
    let outcome = local_result(audit.execute(input.clone(), &(), &mut Bus::new()).await);
    assert!(
        matches!(outcome, Outcome::Fault(error) if error == "Required audit capability missing")
    );
    let access =
        Axon::<UserRequest, UserRequest, String>::new("missing-access").then(IdentityVerifier);
    let mut bus = Bus::new();
    let outcome = local_result(access.execute(input, &(), &mut bus).await);
    assert!(matches!(outcome, Outcome::Fault(error) if error == "Required identity missing"));
    assert!(!bus.has::<String>());
}
