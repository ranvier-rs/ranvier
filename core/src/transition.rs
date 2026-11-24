//! # Transition: Typed State Transformation
//!
//! The `Transition` trait defines the contract for state transformations within a Decision Tree.
//!
//! ## Design Philosophy
//!
//! * **Explicit Input/Output**: Every transition declares `From` and `To` types
//! * **No Hidden Effects**: All effects must go through the `Bus`
//! * **Outcome-Based Control Flow**: Returns `Outcome` not `Result`

use crate::bus::{Bus, BusAccessPolicy};
use crate::outcome::Outcome;
use crate::schematic::SourceLocation;
use async_trait::async_trait;
use std::fmt::Debug;

/// The contract for a Typed State Transition.
///
/// `Transition` converts state `From` to `Outcome<To, Error>`.
/// All transitions are async and receive access to the `Bus` for resource injection.
///
/// ## Example
///
/// ```rust
/// use async_trait::async_trait;
/// use ranvier_core::prelude::*;
///
/// # #[derive(Clone)]
/// # struct ValidateUser;
/// # #[async_trait::async_trait]
/// # impl Transition<String, String> for ValidateUser {
/// #     type Error = std::convert::Infallible;
/// #     type Resources = ();
/// #     async fn run(
/// #         &self,
/// #         input: String,
/// #         _resources: &Self::Resources,
/// #         _bus: &mut Bus,
/// #     ) -> Outcome<String, Self::Error> {
/// #         Outcome::next(format!("validated: {}", input))
/// #     }
/// # }
/// #
/// # #[async_trait::async_trait]
/// # impl Transition<i32, i32> for DoubleValue {
/// #     type Error = std::convert::Infallible;
/// #     type Resources = ();
/// #     async fn run(
/// #         &self,
/// #         input: i32,
/// #         _resources: &Self::Resources,
/// #         _bus: &mut Bus,
/// #     ) -> Outcome<i32, Self::Error> {
/// #         Outcome::next(input * 2)
/// #     }
/// # }
/// # struct DoubleValue;
/// ```
#[async_trait]
pub trait Transition<From, To>: Send + Sync + 'static
where
    From: Send + 'static,
    To: Send + 'static,
{
    /// Domain-specific error type (e.g., AuthError, ValidationError)
    type Error: Send + Sync + Debug + 'static;

    /// The type of resources required by this transition.
    /// This follows the "Hard-Wired Types" principle from the Master Plan and
    /// is the compile-time dependency boundary. It does not make resources read
    /// dynamically from `Bus` compile-time-present.
    type Resources: Send + Sync + 'static;

    /// Execute the transition.
    ///
    /// # Parameters
    ///
    /// * `state` - The input state of type `From`
    /// * `resources` - Typed access to required resources
    /// * `bus` - The base Bus (for cross-cutting concerns like telemetry)
    ///
    /// # Returns
    ///
    /// An `Outcome<To, Self::Error>` determining the next step.
    /// Returns a human-readable label for this transition.
    /// Defaults to the type name.
    fn label(&self) -> String {
        let full = std::any::type_name::<Self>();
        full.split("::").last().unwrap_or(full).to_string()
    }

    /// Returns a detailed description of what this transition does.
    fn description(&self) -> Option<String> {
        None
    }

    /// Returns the visual position of this transition in a schematic.
    /// (x, y) coordinates.
    fn position(&self) -> Option<(f32, f32)> {
        None
    }

    /// Optional transition-scoped Bus access policy (M143).
    ///
    /// Default is unrestricted access for backward compatibility.
    fn bus_access_policy(&self) -> Option<BusAccessPolicy> {
        None
    }

    /// Optional JSON Schema for the input type of this transition.
    ///
    /// When `#[transition(schema)]` is used, this returns the JSON Schema
    /// generated from the input type via `schemars::schema_for!()`.
    fn input_schema(&self) -> Option<serde_json::Value> {
        None
    }

    /// Optional location of this transition's definition.
    ///
    /// `#[transition]` returns the location of the annotated function. Manual
    /// implementations return `None` unless they supply one. Axon builders copy
    /// this value into [`Node::definition_source`](crate::schematic::Node::definition_source);
    /// the attachment call site is recorded separately as `attachment_source`.
    fn definition_source(&self) -> Option<SourceLocation> {
        None
    }

    /// Execute the transition.
    ///
    /// # Parameters
    ///
    /// * `state` - The input state of type `From`
    /// * `resources` - Typed access to required resources
    /// * `bus` - The base Bus (for cross-cutting concerns like telemetry)
    ///
    /// # Returns
    ///
    /// An `Outcome<To, Self::Error>` determining the next step.
    async fn run(
        &self,
        state: From,
        resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<To, Self::Error>;
}

/// Blanket implementation for `Arc<T>` where `T: Transition`.
///
/// This allows sharing transitions across multiple Axons.
#[async_trait]
impl<T, From, To> Transition<From, To> for std::sync::Arc<T>
where
    T: Transition<From, To> + Send + Sync + 'static,
    From: Send + 'static,
    To: Send + 'static,
{
    type Error = T::Error;
    type Resources = T::Resources;

    async fn run(
        &self,
        state: From,
        resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<To, Self::Error> {
        self.as_ref().run(state, resources, bus).await
    }

    fn bus_access_policy(&self) -> Option<BusAccessPolicy> {
        self.as_ref().bus_access_policy()
    }

    fn input_schema(&self) -> Option<serde_json::Value> {
        self.as_ref().input_schema()
    }

    fn definition_source(&self) -> Option<SourceLocation> {
        self.as_ref().definition_source()
    }

    fn label(&self) -> String {
        self.as_ref().label()
    }

    fn description(&self) -> Option<String> {
        self.as_ref().description()
    }

    fn position(&self) -> Option<(f32, f32)> {
        self.as_ref().position()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct AddOne;

    #[async_trait]
    impl Transition<i32, i32> for AddOne {
        type Error = std::convert::Infallible;
        type Resources = ();

        async fn run(
            &self,
            state: i32,
            _resources: &Self::Resources,
            _bus: &mut Bus,
        ) -> Outcome<i32, Self::Error> {
            Outcome::Next(state + 1)
        }
    }

    #[tokio::test]
    async fn test_transition_basic() {
        let mut bus = Bus::new();
        let result = AddOne.run(41, &(), &mut bus).await;
        assert!(matches!(result, Outcome::Next(42)));
    }

    #[test]
    fn default_input_schema_returns_none() {
        let t = AddOne;
        assert!(t.input_schema().is_none());
    }

    struct WithSchema;

    #[async_trait]
    impl Transition<String, String> for WithSchema {
        type Error = String;
        type Resources = ();

        fn input_schema(&self) -> Option<serde_json::Value> {
            Some(serde_json::json!({"type": "string"}))
        }

        async fn run(
            &self,
            state: String,
            _resources: &Self::Resources,
            _bus: &mut Bus,
        ) -> Outcome<String, Self::Error> {
            Outcome::Next(state)
        }
    }

    #[test]
    fn custom_input_schema_returns_value() {
        let t = WithSchema;
        let schema = t.input_schema().unwrap();
        assert_eq!(schema["type"], "string");
    }

    #[test]
    fn arc_wrapped_transition_forwards_input_schema() {
        let t: std::sync::Arc<WithSchema> = std::sync::Arc::new(WithSchema);
        let schema = t.input_schema().unwrap();
        assert_eq!(schema["type"], "string");
    }

    #[test]
    fn manual_transition_has_no_definition_source() {
        assert!(AddOne.definition_source().is_none());
    }

    struct WithDefinition;

    #[async_trait]
    impl Transition<i32, i32> for WithDefinition {
        type Error = std::convert::Infallible;
        type Resources = ();

        fn definition_source(&self) -> Option<SourceLocation> {
            Some(SourceLocation::new("src/steps.rs", 18))
        }

        async fn run(
            &self,
            state: i32,
            _resources: &Self::Resources,
            _bus: &mut Bus,
        ) -> Outcome<i32, Self::Error> {
            Outcome::Next(state)
        }
    }

    #[test]
    fn arc_wrapped_transition_forwards_definition_source() {
        let t: std::sync::Arc<WithDefinition> = std::sync::Arc::new(WithDefinition);
        let source = t.definition_source().unwrap();
        assert_eq!((source.file.as_str(), source.line), ("src/steps.rs", 18));
    }

    #[test]
    fn arc_wrapped_transition_forwards_label_and_description() {
        let t: std::sync::Arc<WithDefinition> = std::sync::Arc::new(WithDefinition);
        // Without forwarding, the default would report `WithDefinition>`.
        assert_eq!(t.label(), "WithDefinition");
        assert_eq!(t.description(), None);
    }

    /// Overrides every metadata method so wrappers can be checked for forwarding.
    struct FullMetadata;

    #[async_trait]
    impl Transition<i32, i32> for FullMetadata {
        type Error = std::convert::Infallible;
        type Resources = ();

        fn label(&self) -> String {
            "full".to_string()
        }

        fn description(&self) -> Option<String> {
            Some("all metadata".to_string())
        }

        fn position(&self) -> Option<(f32, f32)> {
            Some((12.0, 34.0))
        }

        fn bus_access_policy(&self) -> Option<BusAccessPolicy> {
            Some(BusAccessPolicy::allow_only(vec![
                crate::bus::BusTypeRef::of::<u8>(),
            ]))
        }

        fn input_schema(&self) -> Option<serde_json::Value> {
            Some(serde_json::json!({"type": "integer"}))
        }

        fn definition_source(&self) -> Option<SourceLocation> {
            Some(SourceLocation::new("src/full.rs", 7))
        }

        async fn run(
            &self,
            state: i32,
            _resources: &Self::Resources,
            _bus: &mut Bus,
        ) -> Outcome<i32, Self::Error> {
            Outcome::Next(state)
        }
    }

    fn assert_full_metadata<T: Transition<i32, i32>>(t: &T) {
        assert_eq!(t.label(), "full");
        assert_eq!(t.description().as_deref(), Some("all metadata"));
        assert_eq!(t.position(), Some((12.0, 34.0)));
        let policy = t.bus_access_policy().expect("bus policy forwarded");
        assert_eq!(policy.allow.map(|a| a.len()), Some(1));
        assert_eq!(
            t.input_schema(),
            Some(serde_json::json!({"type": "integer"}))
        );
        let source = t.definition_source().expect("definition source forwarded");
        assert_eq!((source.file.as_str(), source.line), ("src/full.rs", 7));
    }

    #[test]
    fn wrappers_forward_every_metadata_method() {
        assert_full_metadata(&FullMetadata);
        assert_full_metadata(&std::sync::Arc::new(FullMetadata));
        assert_full_metadata(&crate::telemetry::Traced::new(FullMetadata, "full"));
        assert_full_metadata(&std::sync::Arc::new(crate::telemetry::Traced::new(
            FullMetadata,
            "full",
        )));
    }
}
