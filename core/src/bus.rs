//! # Bus: Type-Indexed Runtime Context
//!
//! The `Bus` is a per-execution map keyed by Rust resource type.
//!
//! ## Design Philosophy
//!
//! * **It is NOT a global singleton.**
//! * It is passed explicitly to every transition.
//! * It may hold cloned application handles such as DB pools and configuration.
//! * A protocol adapter may inject request context such as authentication or a
//!   tenant ID into a fresh Bus for that execution.
//! * It must not be shared as mutable context across concurrent requests.
//!
//! Generic access (`get::<T>()`) checks the requested Rust type at compile
//! time, but resource presence and access policy are checked at runtime.
//! Compile-time transition dependencies belong in `Transition::Resources`.
//!
//! ## Protocol Agnosticism
//!
//! The Bus is protocol-agnostic. HTTP-specific types (Request, Response)
//! belong in the **HTTP Adapter Layer**, not in the core Bus.

use std::any::{Any, TypeId, type_name};
use std::collections::HashSet;
use std::sync::Arc;

use ahash::AHashMap;
use uuid::Uuid;

use crate::cancellation::CancellationToken;

/// Type reference used by bus access policy declarations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BusTypeRef {
    pub type_id: TypeId,
    pub type_name: &'static str,
}

impl BusTypeRef {
    pub fn of<T: Any + Send + Sync + 'static>() -> Self {
        Self {
            type_id: TypeId::of::<T>(),
            type_name: type_name::<T>(),
        }
    }
}

/// Transition-scoped bus access policy.
///
/// - `allow`: when present, only listed resource types are accessible.
/// - `deny`: listed resource types are always denied.
#[derive(Debug, Clone, Default)]
pub struct BusAccessPolicy {
    pub allow: Option<Vec<BusTypeRef>>,
    pub deny: Vec<BusTypeRef>,
}

impl BusAccessPolicy {
    pub fn allow_only(types: Vec<BusTypeRef>) -> Self {
        Self {
            allow: Some(types),
            deny: Vec::new(),
        }
    }

    pub fn deny_only(types: Vec<BusTypeRef>) -> Self {
        Self {
            allow: None,
            deny: types,
        }
    }
}

#[derive(Debug, Clone)]
struct BusAccessGuard {
    transition_label: Arc<str>,
    allow: Option<HashSet<TypeId>>,
    allow_names: Arc<[&'static str]>,
    deny: HashSet<TypeId>,
    deny_names: Arc<[&'static str]>,
}

impl BusAccessGuard {
    fn from_policy(transition_label: String, policy: BusAccessPolicy) -> Self {
        let allow_names: Arc<[&'static str]> = policy
            .allow
            .as_ref()
            .map(|types| types.iter().map(|t| t.type_name).collect())
            .unwrap_or_default();
        let allow = policy
            .allow
            .map(|types| types.into_iter().map(|t| t.type_id).collect::<HashSet<_>>());
        let deny_names: Arc<[&'static str]> = policy.deny.iter().map(|t| t.type_name).collect();
        let deny = policy
            .deny
            .into_iter()
            .map(|type_ref| type_ref.type_id)
            .collect::<HashSet<_>>();
        Self {
            transition_label: transition_label.into(),
            allow,
            allow_names,
            deny,
            deny_names,
        }
    }
}

/// Opaque transition access state owned by a framework invocation.
/// Runtime entry may suspend a caller guard for framework work and must restore
/// it after cleanup. This is not an authorization boundary against trusted Rust
/// code, which already has explicit policy mutation methods.
#[derive(Debug)]
pub struct BusAccessScope(Option<BusAccessGuard>);

/// Opaque original resource storage for a nested framework invocation.
/// Must be restored to the same Bus after child futures are dropped. This is a
/// trusted framework API, not an authorization boundary against trusted Rust.
#[doc(hidden)]
#[must_use = "restore the resource scope after nested invocation cleanup"]
pub struct BusResourceScope {
    type_id: TypeId,
    local: Option<Box<dyn Any + Send + Sync>>,
    shared: Option<Arc<dyn Any + Send + Sync>>,
}

/// Bus access error with policy context.
#[derive(Debug, Clone)]
pub enum BusAccessError {
    Unauthorized {
        transition: String,
        resource: &'static str,
        allow: Option<Vec<&'static str>>,
        deny: Vec<&'static str>,
    },
    NotFound {
        resource: &'static str,
    },
}

impl std::fmt::Display for BusAccessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BusAccessError::Unauthorized {
                transition,
                resource,
                allow,
                deny,
            } => {
                write!(
                    f,
                    "Bus access denied in transition `{transition}` for resource `{resource}`"
                )?;
                if let Some(allow_list) = allow {
                    write!(f, " (allow={allow_list:?})")?;
                }
                if !deny.is_empty() {
                    write!(f, " (deny={deny:?})")?;
                }
                Ok(())
            }
            BusAccessError::NotFound { resource } => {
                write!(f, "Bus resource not found: `{resource}`")
            }
        }
    }
}

impl std::error::Error for BusAccessError {}

/// Type-indexed per-execution resource and context container.
///
/// The requested `T` is statically typed, while presence and authorization are
/// runtime properties. Use `Transition::Resources` for compile-time-declared
/// dependencies and this container for adapter-injected or cross-cutting
/// execution context.
pub struct Bus {
    /// Type-indexed execution-local resource storage.
    resources: AHashMap<std::any::TypeId, Box<dyn Any + Send + Sync>>,
    /// Explicitly shareable local entries. Parallel forks inherit cloned
    /// handles to these values as read-only context.
    shared_resources: AHashMap<std::any::TypeId, Arc<dyn Any + Send + Sync>>,
    /// Read-only entries inherited from a parent parallel context.
    inherited_resources: AHashMap<std::any::TypeId, Arc<dyn Any + Send + Sync>>,
    /// Optional unique identifier for this Bus instance
    pub id: Uuid,
    /// Optional transition-scoped access guard (M143 opt-in)
    access_guard: Option<BusAccessGuard>,
    /// Framework-owned cooperative cancellation control. This is separate
    /// from type-erased application context so transition access policy and
    /// isolated parallel application Bus semantics cannot hide it.
    cancellation_token: Option<CancellationToken>,
}

/// A local entry that shares its value with the owner until it is changed.
/// The functions carry the `Clone` bound that the accessors do not have.
struct Snapshot<T> {
    value: Arc<T>,
    make_mut: fn(&mut Arc<T>) -> &mut T,
    into_owned: fn(Arc<T>) -> T,
}

/// The value of a local entry, stored as itself or as a [`Snapshot`].
#[inline]
fn local_ref<T: Any + Send + Sync + 'static>(entry: &(dyn Any + Send + Sync)) -> Option<&T> {
    entry.downcast_ref::<T>().or_else(|| {
        entry
            .downcast_ref::<Snapshot<T>>()
            .map(|snapshot| &*snapshot.value)
    })
}

impl Bus {
    /// Create a new empty Bus with unrestricted access.
    ///
    /// Unrestricted access is retained for compatibility. A transition's
    /// optional [`BusAccessPolicy`] installs a runtime guard during execution.
    #[inline]
    pub fn new() -> Self {
        Self {
            resources: AHashMap::new(),
            shared_resources: AHashMap::new(),
            inherited_resources: AHashMap::new(),
            id: Uuid::new_v4(),
            access_guard: None,
            cancellation_token: None,
        }
    }

    /// Insert a resource into the Bus.
    ///
    /// If a resource of this type already exists, it will be replaced.
    ///
    /// # Example
    ///
    /// ```rust
    /// # use ranvier_core::Bus;
    /// # let db_pool = "PgPool"; // simplified
    /// let mut bus = Bus::new();
    /// bus.insert(db_pool);
    /// ```
    /// Denied insertion is logged and leaves the original resource unchanged.
    #[inline]
    pub fn insert<T: Any + Send + Sync + 'static>(&mut self, resource: T) {
        if let Err(err) = self.try_insert(resource) {
            tracing::error!("{err}");
        }
    }

    /// Insert local context with explicit policy acknowledgement.
    /// Rejection preserves existing local/shared storage and returns no value data.
    #[inline]
    pub fn try_insert<T: Any + Send + Sync + 'static>(
        &mut self,
        resource: T,
    ) -> Result<(), BusAccessError> {
        self.ensure_access::<T>()?;
        let type_id = std::any::TypeId::of::<T>();
        self.shared_resources.remove(&type_id);
        self.resources.insert(type_id, Box::new(resource));
        Ok(())
    }

    /// Insert a local value without copying it out of `resource`.
    ///
    /// Behaves like [`insert`](Self::insert): the value is read, changed and
    /// removed as a `T` and is not inherited by forks. It is copied only when
    /// it is changed or removed, and the owner of `resource` never sees the
    /// change.
    #[doc(hidden)]
    pub fn insert_snapshot<T: Any + Send + Sync + Clone + 'static>(&mut self, resource: Arc<T>) {
        if let Err(err) = self.ensure_access::<T>() {
            tracing::error!("{err}");
            return;
        }
        let type_id = TypeId::of::<T>();
        self.shared_resources.remove(&type_id);
        self.resources.insert(
            type_id,
            Box::new(Snapshot {
                value: resource,
                make_mut: Arc::make_mut,
                into_owned: Arc::unwrap_or_clone,
            }),
        );
    }

    /// Insert a value that explicit parallel Bus forks may inherit.
    ///
    /// A fork reads the value through a reference-counted, structurally
    /// read-only handle. Branch-local inserts may shadow it, but branch writes
    /// are not merged back into this Bus. The value does not need to implement
    /// `Clone`. Denied insertion is logged and preserves the original value.
    #[inline]
    pub fn insert_shared<T: Any + Send + Sync + 'static>(&mut self, resource: T) {
        if let Err(err) = self.try_insert_shared(resource) {
            tracing::error!("{err}");
        }
    }

    /// Insert explicitly shareable context with policy acknowledgement.
    /// Rejection preserves the existing value and its storage ownership.
    #[inline]
    pub fn try_insert_shared<T: Any + Send + Sync + 'static>(
        &mut self,
        resource: T,
    ) -> Result<(), BusAccessError> {
        self.ensure_access::<T>()?;
        let type_id = TypeId::of::<T>();
        self.resources.remove(&type_id);
        self.shared_resources.insert(type_id, Arc::new(resource));
        Ok(())
    }

    /// Read a resource from the Bus.
    ///
    /// Returns `None` if the resource type is not present **or** if access is
    /// denied by an active [`BusAccessPolicy`]. Policy violations are logged
    /// via `tracing::error!` instead of panicking, so a misconfigured policy
    /// cannot crash the server.
    ///
    /// For explicit error handling, use [`get`](Bus::get) which returns
    /// `Result<&T, BusAccessError>`.
    ///
    /// # Example
    ///
    /// ```rust
    /// # use ranvier_core::Bus;
    /// # let mut bus = Bus::new();
    /// # bus.insert(42i32);
    /// let value = bus.read::<i32>().unwrap();
    /// assert_eq!(*value, 42);
    /// ```
    #[inline]
    pub fn read<T: Any + Send + Sync + 'static>(&self) -> Option<&T> {
        match self.get::<T>() {
            Ok(value) => Some(value),
            Err(BusAccessError::NotFound { .. }) => None,
            Err(err) => {
                tracing::error!("{err}");
                None
            }
        }
    }

    /// Read a mutable reference to a resource from the Bus.
    ///
    /// Returns `None` if the resource type is not present or access is denied.
    /// Policy violations are logged via `tracing::error!` instead of panicking.
    ///
    /// For explicit error handling, use [`get_mut`](Bus::get_mut).
    #[inline]
    pub fn read_mut<T: Any + Send + Sync + 'static>(&mut self) -> Option<&mut T> {
        match self.get_mut::<T>() {
            Ok(value) => Some(value),
            Err(BusAccessError::NotFound { .. }) => None,
            Err(err) => {
                tracing::error!("{err}");
                None
            }
        }
    }

    /// Read a resource with explicit policy/not-found error details.
    #[inline]
    pub fn get<T: Any + Send + Sync + 'static>(&self) -> Result<&T, BusAccessError> {
        self.ensure_access::<T>()?;
        let type_id = TypeId::of::<T>();
        if let Some(resource) = self.resources.get(&type_id) {
            return local_ref::<T>(resource.as_ref()).ok_or(BusAccessError::NotFound {
                resource: type_name::<T>(),
            });
        }
        if let Some(resource) = self.shared_resources.get(&type_id) {
            return resource
                .as_ref()
                .downcast_ref::<T>()
                .ok_or(BusAccessError::NotFound {
                    resource: type_name::<T>(),
                });
        }
        if let Some(resource) = self.inherited_resources.get(&type_id) {
            return resource
                .as_ref()
                .downcast_ref::<T>()
                .ok_or(BusAccessError::NotFound {
                    resource: type_name::<T>(),
                });
        }
        Err(BusAccessError::NotFound {
            resource: type_name::<T>(),
        })
    }

    /// Read a mutable resource with explicit policy/not-found error details.
    #[inline]
    pub fn get_mut<T: Any + Send + Sync + 'static>(&mut self) -> Result<&mut T, BusAccessError> {
        self.ensure_access::<T>()?;
        let type_id = TypeId::of::<T>();
        if let Some(resource) = self.resources.get_mut(&type_id) {
            if resource.is::<T>() {
                return resource
                    .downcast_mut::<T>()
                    .ok_or(BusAccessError::NotFound {
                        resource: type_name::<T>(),
                    });
            }
            return resource
                .downcast_mut::<Snapshot<T>>()
                .map(|snapshot| (snapshot.make_mut)(&mut snapshot.value))
                .ok_or(BusAccessError::NotFound {
                    resource: type_name::<T>(),
                });
        }
        if let Some(resource) = self.shared_resources.get_mut(&type_id) {
            return Arc::get_mut(resource)
                .and_then(|resource| resource.downcast_mut::<T>())
                .ok_or_else(Self::aliased_shared_mutation_error::<T>);
        }
        if self.inherited_resources.contains_key(&type_id) {
            return Err(Self::inherited_mutation_error::<T>());
        }
        Err(BusAccessError::NotFound {
            resource: type_name::<T>(),
        })
    }

    /// Check if a resource type exists in the Bus.
    ///
    /// Returns `false` if access is denied by an active policy (logged via
    /// `tracing::error!`).
    #[inline]
    pub fn has<T: Any + Send + Sync + 'static>(&self) -> bool {
        if let Err(err) = self.ensure_access::<T>() {
            tracing::error!("{err}");
            return false;
        }
        let type_id = std::any::TypeId::of::<T>();
        self.resources.contains_key(&type_id)
            || self.shared_resources.contains_key(&type_id)
            || self.inherited_resources.contains_key(&type_id)
    }

    /// Remove a resource from the Bus.
    ///
    /// Returns the resource if it was present, `None` otherwise.
    /// Returns `None` if access is denied by an active policy (logged via
    /// `tracing::error!`).
    pub fn remove<T: Any + Send + Sync + 'static>(&mut self) -> Option<T> {
        if let Err(err) = self.ensure_access::<T>() {
            tracing::error!("{err}");
            return None;
        }
        let type_id = std::any::TypeId::of::<T>();
        if let Some(resource) = self.resources.remove(&type_id) {
            return match resource.downcast::<T>() {
                Ok(resource) => Some(*resource),
                Err(resource) => resource
                    .downcast::<Snapshot<T>>()
                    .ok()
                    .map(|snapshot| (snapshot.into_owned)(snapshot.value)),
            };
        }
        if let Some(resource) = self.shared_resources.remove(&type_id) {
            return match Arc::downcast::<T>(resource) {
                Ok(resource) => match Arc::try_unwrap(resource) {
                    Ok(resource) => Some(resource),
                    Err(resource) => {
                        let resource: Arc<dyn Any + Send + Sync> = resource;
                        self.shared_resources.insert(type_id, resource);
                        tracing::error!("{}", Self::aliased_shared_mutation_error::<T>());
                        None
                    }
                },
                Err(resource) => {
                    self.shared_resources.insert(type_id, resource);
                    None
                }
            };
        }
        if self.inherited_resources.contains_key(&type_id) {
            tracing::error!("{}", Self::inherited_mutation_error::<T>());
        }
        None
    }

    /// Get the number of resources in the Bus.
    pub fn len(&self) -> usize {
        self.resources
            .keys()
            .chain(self.shared_resources.keys())
            .chain(self.inherited_resources.keys())
            .copied()
            .collect::<HashSet<_>>()
            .len()
    }

    /// Check if the Bus is empty.
    pub fn is_empty(&self) -> bool {
        self.resources.is_empty()
            && self.shared_resources.is_empty()
            && self.inherited_resources.is_empty()
    }

    /// Provide a resource to the Bus.
    ///
    /// Semantic alias for [`insert`](Bus::insert) that makes the intent clearer
    /// when injecting external library handles (DB pools, HTTP clients, etc.).
    ///
    /// # Example
    ///
    /// ```rust
    /// # use ranvier_core::Bus;
    /// let mut bus = Bus::new();
    /// bus.provide(42i32);
    /// assert_eq!(*bus.read::<i32>().unwrap(), 42);
    /// ```
    #[inline]
    pub fn provide<T: Any + Send + Sync + 'static>(&mut self, resource: T) {
        self.insert(resource);
    }

    /// Provide a value that explicit parallel Bus forks may inherit.
    ///
    /// This is the dependency-injection alias for
    /// [`insert_shared`](Bus::insert_shared).
    #[inline]
    pub fn provide_shared<T: Any + Send + Sync + 'static>(&mut self, resource: T) {
        self.insert_shared(resource);
    }

    /// Create a branch-local Bus overlay for explicit parallel inheritance.
    ///
    /// Only entries inserted with [`insert_shared`](Bus::insert_shared) or
    /// [`provide_shared`](Bus::provide_shared) are inherited. Local branch
    /// writes are discarded with the returned Bus, inherited entries are
    /// structurally read-only, and the new Bus receives a distinct id.
    pub fn fork_for_parallel(&self) -> Self {
        let mut inherited_resources = self.inherited_resources.clone();
        inherited_resources.extend(
            self.shared_resources
                .iter()
                .map(|(type_id, resource)| (*type_id, Arc::clone(resource))),
        );
        Self {
            resources: AHashMap::new(),
            shared_resources: AHashMap::new(),
            inherited_resources,
            id: Uuid::new_v4(),
            access_guard: None,
            cancellation_token: self.cancellation_token.clone(),
        }
    }

    /// Install the cooperative cancellation token for this execution.
    ///
    /// This control-plane value is deliberately separate from application
    /// resources and remains observable under transition Bus access policies.
    pub fn set_cancellation_token(&mut self, token: CancellationToken) {
        self.cancellation_token = Some(token);
    }

    /// Replace the cancellation owner, returning the previous owner.
    /// Supports scoped adapter execution and restoration of an absent token.
    pub fn replace_cancellation_token(
        &mut self,
        token: Option<CancellationToken>,
    ) -> Option<CancellationToken> {
        std::mem::replace(&mut self.cancellation_token, token)
    }

    /// Read the cooperative cancellation token for this execution.
    pub fn cancellation_token(&self) -> Option<&CancellationToken> {
        self.cancellation_token.as_ref()
    }

    /// Require a resource from the Bus, panicking if it is missing or denied.
    ///
    /// Use this when the resource is expected to always be present (e.g., injected
    /// at startup). For optional resources, use [`try_require`](Bus::try_require).
    ///
    /// # Panics
    ///
    /// Panics if the resource type `T` has not been inserted or an active policy
    /// denies access. Production paths that need to distinguish those cases
    /// should use [`get`](Bus::get).
    ///
    /// # Example
    ///
    /// ```rust
    /// # use ranvier_core::Bus;
    /// let mut bus = Bus::new();
    /// bus.provide(42i32);
    /// let value: &i32 = bus.require::<i32>();
    /// assert_eq!(*value, 42);
    /// ```
    #[inline]
    pub fn require<T: Any + Send + Sync + 'static>(&self) -> &T {
        self.read::<T>().unwrap_or_else(|| {
            panic!(
                "Bus: required resource `{}` not found. Did you forget to call bus.provide()?",
                std::any::type_name::<T>()
            )
        })
    }

    /// Try to require a resource from the Bus, returning `None` if missing.
    ///
    /// Semantic alias for [`read`](Bus::read) that pairs with [`provide`](Bus::provide)
    /// and [`require`](Bus::require) for consistent naming.
    ///
    /// # Example
    ///
    /// ```rust
    /// # use ranvier_core::Bus;
    /// let bus = Bus::new();
    /// assert!(bus.try_require::<i32>().is_none());
    /// ```
    #[inline]
    pub fn try_require<T: Any + Send + Sync + 'static>(&self) -> Option<&T> {
        self.read::<T>()
    }

    /// Read a resource and clone it in one step.
    ///
    /// Equivalent to `bus.get::<T>().map(Clone::clone)` but more concise.
    /// Useful when a transition needs an owned copy (e.g., `PgPool`, `Arc<T>`).
    ///
    /// Returns `Err(BusAccessError::NotFound)` if the resource is missing, or
    /// `Err(BusAccessError::Unauthorized)` if an access policy denies it.
    ///
    /// # Example
    ///
    /// ```rust
    /// # use ranvier_core::Bus;
    /// let mut bus = Bus::new();
    /// bus.provide(42i32);
    /// let value: i32 = bus.get_cloned::<i32>().unwrap();
    /// assert_eq!(value, 42);
    /// ```
    #[inline]
    pub fn get_cloned<T: Any + Send + Sync + Clone + 'static>(&self) -> Result<T, BusAccessError> {
        self.get::<T>().cloned()
    }

    /// Set transition-scoped policy. `None` keeps access unrestricted.
    pub fn set_access_policy(
        &mut self,
        transition_label: impl Into<String>,
        policy: Option<BusAccessPolicy>,
    ) {
        self.access_guard =
            policy.map(|policy| BusAccessGuard::from_policy(transition_label.into(), policy));
    }

    /// Preserve exact original storage while exposing a child working copy.
    /// Unique local/shared values are cloned for the child; already aliased and
    /// inherited values retain their read-only mutation restrictions. Restore
    /// discards child overlays and reinstates the original allocation/absence.
    /// Scopes must be restored in reverse creation order on the same Bus.
    /// Only use after framework access has been suspended, and restore after
    /// the nested invocation's futures and Bus borrows have been dropped.
    #[doc(hidden)]
    pub fn begin_resource_scope<T: Any + Send + Sync + Clone + 'static>(
        &mut self,
    ) -> BusResourceScope {
        let type_id = TypeId::of::<T>();
        // Clone before removing anything: a panicking Clone must not lose the
        // original slot. No resource payload is formatted or logged here.
        let local_copy: Option<Box<dyn Any + Send + Sync>> =
            self.resources.get(&type_id).and_then(|entry| {
                if let Some(snapshot) = entry.downcast_ref::<Snapshot<T>>() {
                    return Some(Box::new(Snapshot {
                        value: Arc::clone(&snapshot.value),
                        ..*snapshot
                    }) as _);
                }
                let value = entry.downcast_ref::<T>()?.clone();
                Some(Box::new(value) as _)
            });
        let shared_copy = self
            .shared_resources
            .get(&type_id)
            .filter(|v| Arc::strong_count(v) == 1)
            .and_then(|v| v.downcast_ref::<T>())
            .cloned();
        let local = self.resources.remove(&type_id);
        let shared = if shared_copy.is_some() {
            self.shared_resources.remove(&type_id)
        } else {
            self.shared_resources.get(&type_id).cloned()
        };
        if let Some(copy) = local_copy {
            self.resources.insert(type_id, copy);
        }
        if let Some(copy) = shared_copy {
            self.shared_resources.insert(type_id, Arc::new(copy));
        }
        BusResourceScope {
            type_id,
            local,
            shared,
        }
    }

    /// Restore original local/shared ownership or absence after child cleanup.
    /// Inherited storage is unchanged; any child local overlays are discarded.
    #[doc(hidden)]
    pub fn restore_resource_scope(&mut self, scope: BusResourceScope) {
        self.resources.remove(&scope.type_id);
        self.shared_resources.remove(&scope.type_id);
        if let Some(value) = scope.local {
            self.resources.insert(scope.type_id, value);
        }
        if let Some(value) = scope.shared {
            self.shared_resources.insert(scope.type_id, value);
        }
    }

    /// Suspend the current policy for framework-owned invocation setup.
    /// Restore the returned scope after all framework cleanup.
    #[doc(hidden)]
    pub fn take_access_scope(&mut self) -> BusAccessScope {
        BusAccessScope(self.access_guard.take())
    }

    /// Restore a previously suspended invocation policy, including absence.
    #[doc(hidden)]
    pub fn restore_access_scope(&mut self, scope: BusAccessScope) {
        self.access_guard = scope.0;
    }

    /// Clear transition-scoped policy.
    pub fn clear_access_policy(&mut self) {
        self.access_guard = None;
    }

    #[inline]
    fn ensure_access<T: Any + Send + Sync + 'static>(&self) -> Result<(), BusAccessError> {
        let Some(guard) = &self.access_guard else {
            return Ok(());
        };

        let requested = TypeId::of::<T>();
        if guard.deny.contains(&requested) {
            return Err(BusAccessError::Unauthorized {
                transition: guard.transition_label.to_string(),
                resource: type_name::<T>(),
                allow: if guard.allow_names.is_empty() {
                    None
                } else {
                    Some(guard.allow_names.to_vec())
                },
                deny: guard.deny_names.to_vec(),
            });
        }

        if let Some(allow) = &guard.allow
            && !allow.contains(&requested)
        {
            return Err(BusAccessError::Unauthorized {
                transition: guard.transition_label.to_string(),
                resource: type_name::<T>(),
                allow: Some(guard.allow_names.to_vec()),
                deny: guard.deny_names.to_vec(),
            });
        }

        Ok(())
    }

    fn inherited_mutation_error<T: Any + Send + Sync + 'static>() -> BusAccessError {
        BusAccessError::Unauthorized {
            transition: "parallel inherited context is read-only".to_string(),
            resource: type_name::<T>(),
            allow: None,
            deny: vec![type_name::<T>()],
        }
    }

    fn aliased_shared_mutation_error<T: Any + Send + Sync + 'static>() -> BusAccessError {
        BusAccessError::Unauthorized {
            transition: "shared Bus context is currently inherited by a branch".to_string(),
            resource: type_name::<T>(),
            allow: None,
            deny: vec![type_name::<T>()],
        }
    }
}

impl Default for Bus {
    fn default() -> Self {
        Self::new()
    }
}

/// Unique identifier for a connection (e.g., WebSocket connection).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConnectionId(pub Uuid);

impl Default for ConnectionId {
    fn default() -> Self {
        Self(Uuid::new_v4())
    }
}

impl ConnectionId {
    pub fn new() -> Self {
        Self::default()
    }
}

/// A specialized Bus that guarantees a Connection context exists.
///
/// This prevents logic that requires a connection from running in a
/// connection-less context (e.g., HTTP).
pub struct ConnectionBus {
    /// The underlying resource Bus
    pub bus: Bus,
    /// The connection identifier
    pub id: ConnectionId,
}

impl ConnectionBus {
    /// Create a new ConnectionBus with the given ID.
    pub fn new(id: ConnectionId) -> Self {
        Self {
            bus: Bus::new(),
            id,
        }
    }

    /// Create a ConnectionBus from an existing Bus.
    pub fn from_bus(id: ConnectionId, bus: Bus) -> Self {
        Self { bus, id }
    }

    /// Get the connection ID.
    pub fn connection_id(&self) -> ConnectionId {
        self.id
    }
}

impl std::ops::Deref for ConnectionBus {
    type Target = Bus;

    fn deref(&self) -> &Self::Target {
        &self.bus
    }
}

impl std::ops::DerefMut for ConnectionBus {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.bus
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_scope_clone_panic_keeps_original_slot_and_lifo_restores() {
        struct PanicClone(i32);
        impl Clone for PanicClone {
            fn clone(&self) -> Self {
                panic!("synthetic clone panic");
            }
        }
        let mut bus = Bus::new();
        bus.insert(PanicClone(7));
        let ptr = bus.read::<PanicClone>().unwrap() as *const PanicClone;
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = bus.begin_resource_scope::<PanicClone>();
            }))
            .is_err()
        );
        assert_eq!(bus.read::<PanicClone>().unwrap().0, 7);
        assert_eq!(bus.read::<PanicClone>().unwrap() as *const PanicClone, ptr);
        bus.insert_shared("parent".to_string());
        let parent = bus.read::<String>().unwrap() as *const String;
        let first = bus.begin_resource_scope::<String>();
        bus.insert_shared("child".to_string());
        let child = bus.read::<String>().unwrap() as *const String;
        let second = bus.begin_resource_scope::<String>();
        bus.insert("grandchild".to_string());
        bus.restore_resource_scope(second);
        assert_eq!(bus.read::<String>().unwrap() as *const String, child);
        assert_eq!(bus.read::<String>().unwrap(), "child");
        bus.restore_resource_scope(first);
        assert_eq!(bus.read::<String>().unwrap() as *const String, parent);
        assert_eq!(bus.read::<String>().unwrap(), "parent");
    }

    #[test]
    fn resource_scope_restores_exact_storage_and_shared_restrictions() {
        for mode in 0..5 {
            let mut parent = Bus::new();
            if mode == 1 {
                parent.insert("parent".to_string());
            }
            if mode >= 2 {
                parent.insert_shared("parent".to_string());
            }
            let mut fork = if mode >= 3 {
                Some(parent.fork_for_parallel())
            } else {
                None
            };
            let bus = if mode == 4 {
                fork.as_mut().unwrap()
            } else {
                &mut parent
            };
            let local_ptr = bus
                .resources
                .get(&TypeId::of::<String>())
                .map(|v| v.downcast_ref::<String>().unwrap() as *const String);
            let shared_ptr = bus
                .shared_resources
                .get(&TypeId::of::<String>())
                .map(Arc::as_ptr);
            let scope = bus.begin_resource_scope::<String>();
            if mode >= 3 {
                assert!(bus.remove::<String>().is_none());
            } else {
                assert_eq!(bus.remove::<String>().is_some(), mode != 0);
            }
            bus.insert("child".to_string());
            bus.restore_resource_scope(scope);
            assert_eq!(
                bus.read::<String>().map(String::as_str),
                if mode == 0 { None } else { Some("parent") }
            );
            assert_eq!(
                local_ptr,
                bus.resources
                    .get(&TypeId::of::<String>())
                    .map(|v| v.downcast_ref::<String>().unwrap() as *const String)
            );
            assert_eq!(
                shared_ptr,
                bus.shared_resources
                    .get(&TypeId::of::<String>())
                    .map(Arc::as_ptr)
            );
            if mode == 1 {
                assert!(bus.fork_for_parallel().read::<String>().is_none());
            }
            if mode >= 3 {
                assert_eq!(parent.read::<String>().unwrap(), "parent");
                assert_eq!(fork.as_ref().unwrap().read::<String>().unwrap(), "parent");
            }
        }
    }

    #[test]
    fn snapshot_is_a_local_value_that_never_changes_its_owner() {
        let owner = Arc::new(vec![1, 2]);
        let mut bus = Bus::new();
        bus.insert_shared(vec![9]);
        bus.insert_snapshot(Arc::clone(&owner));

        // Read without a copy, and local: it replaced the shared value.
        assert!(std::ptr::eq(bus.read::<Vec<i32>>().unwrap(), &*owner));
        assert!(bus.has::<Vec<i32>>());
        assert_eq!(bus.len(), 1);
        assert!(!bus.fork_for_parallel().has::<Vec<i32>>());

        // A nested scope works on its own value and gives the original back.
        let scope = bus.begin_resource_scope::<Vec<i32>>();
        bus.read_mut::<Vec<i32>>().unwrap().push(3);
        assert_eq!(bus.read::<Vec<i32>>(), Some(&vec![1, 2, 3]));
        bus.restore_resource_scope(scope);
        assert!(std::ptr::eq(bus.read::<Vec<i32>>().unwrap(), &*owner));

        bus.read_mut::<Vec<i32>>().unwrap().push(4);
        assert_eq!(bus.remove::<Vec<i32>>(), Some(vec![1, 2, 4]));
        assert_eq!(bus.remove::<Vec<i32>>(), None);
        assert_eq!(*owner, [1, 2]);

        bus.insert_snapshot(Arc::clone(&owner));
        bus.set_access_policy(
            "guarded".to_string(),
            Some(BusAccessPolicy::deny_only(vec![
                BusTypeRef::of::<Vec<i32>>(),
            ])),
        );
        assert!(bus.get::<Vec<i32>>().is_err());
        assert!(bus.get_mut::<Vec<i32>>().is_err());
        bus.insert_snapshot(Arc::new(vec![7]));
        assert!(bus.remove::<Vec<i32>>().is_none());
        bus.clear_access_policy();
        assert_eq!(bus.read::<Vec<i32>>(), Some(&vec![1, 2]));
    }

    #[test]
    fn test_insert_and_read() {
        let mut bus = Bus::new();
        bus.insert(42i32);

        assert!(bus.has::<i32>());
        assert_eq!(*bus.read::<i32>().unwrap(), 42);
    }

    #[test]
    fn test_read_none() {
        let bus = Bus::new();
        assert!(bus.read::<i32>().is_none());
    }

    #[test]
    fn test_remove() {
        let mut bus = Bus::new();
        bus.insert(42i32);

        let value = bus.remove::<i32>();
        assert_eq!(value, Some(42));
        assert!(!bus.has::<i32>());
    }

    #[test]
    fn test_multiple_types() {
        let mut bus = Bus::new();
        bus.insert(42i32);
        bus.insert("hello".to_string());

        assert_eq!(*bus.read::<i32>().unwrap(), 42);
        assert_eq!(bus.read::<String>().unwrap(), "hello");
    }

    #[test]
    fn bus_policy_allow_only_blocks_unauthorized_get() {
        let mut bus = Bus::new();
        bus.insert(42i32);
        bus.insert("hello".to_string());
        bus.set_access_policy(
            "OnlyInt",
            Some(BusAccessPolicy::allow_only(vec![BusTypeRef::of::<i32>()])),
        );

        let err = bus.get::<String>().expect_err("String should be denied");
        assert!(err.to_string().contains("OnlyInt"));
        assert!(err.to_string().contains("alloc::string::String"));
    }

    #[test]
    fn bus_policy_deny_only_blocks_explicit_type() {
        let mut bus = Bus::new();
        bus.insert(42i32);
        bus.insert("hello".to_string());
        bus.set_access_policy(
            "DenyString",
            Some(BusAccessPolicy::deny_only(vec![BusTypeRef::of::<String>()])),
        );

        let err = bus.get::<String>().expect_err("String should be denied");
        assert!(err.to_string().contains("DenyString"));
    }

    #[test]
    fn test_connection_bus() {
        let id = ConnectionId::new();
        let conn = ConnectionBus::new(id);

        assert_eq!(conn.connection_id(), id);
    }

    #[test]
    fn provide_and_require_round_trip() {
        let mut bus = Bus::new();
        bus.provide(42i32);
        assert_eq!(*bus.require::<i32>(), 42);
    }

    #[test]
    #[should_panic(expected = "required resource")]
    fn require_panics_with_helpful_message_when_missing() {
        let bus = Bus::new();
        let _ = bus.require::<String>();
    }

    #[test]
    fn try_require_returns_none_when_missing() {
        let bus = Bus::new();
        assert!(bus.try_require::<i32>().is_none());
    }

    #[test]
    fn try_require_returns_some_when_present() {
        let mut bus = Bus::new();
        bus.provide("hello".to_string());
        assert_eq!(bus.try_require::<String>().unwrap(), "hello");
    }

    #[test]
    fn fallible_insertions_return_denial_and_acknowledge_allowed_values() {
        let mut bus = Bus::new();
        bus.try_insert_shared("original".to_string()).unwrap();
        bus.set_access_policy(
            "writer",
            Some(BusAccessPolicy::deny_only(vec![BusTypeRef::of::<String>()])),
        );
        for error in [
            bus.try_insert("private-local".to_string()).unwrap_err(),
            bus.try_insert_shared("private-shared".to_string())
                .unwrap_err(),
        ] {
            assert!(
                matches!(&error, BusAccessError::Unauthorized { transition, .. } if transition == "writer")
            );
            assert!(!error.to_string().contains("private-"));
        }
        bus.try_insert(7_i32).unwrap();
        assert_eq!(*bus.get::<i32>().unwrap(), 7);
        bus.clear_access_policy();
        assert_eq!(bus.fork_for_parallel().get::<String>().unwrap(), "original");
        bus.try_insert_shared(8_i32).unwrap();
        assert_eq!(*bus.fork_for_parallel().get::<i32>().unwrap(), 8);
    }

    #[test]
    fn denied_insertions_preserve_local_shared_and_absent_resources() {
        for shared in [false, true] {
            for existing in [false, true] {
                let mut bus = Bus::new();
                if existing {
                    if shared {
                        bus.insert_shared("original".to_string());
                    } else {
                        bus.insert("original".to_string());
                    }
                }
                bus.set_access_policy(
                    "restricted",
                    Some(BusAccessPolicy::deny_only(vec![BusTypeRef::of::<String>()])),
                );
                bus.insert("local-overwrite".to_string());
                bus.insert_shared("shared-overwrite".to_string());
                bus.clear_access_policy();
                assert_eq!(
                    bus.read::<String>().map(String::as_str),
                    if existing { Some("original") } else { None }
                );
            }
        }
    }

    #[test]
    fn test_reinsertion_overwrites_previous_value() {
        let mut bus = Bus::new();
        bus.insert(42i32);
        assert_eq!(*bus.read::<i32>().unwrap(), 42);

        bus.insert(100i32);
        assert_eq!(*bus.read::<i32>().unwrap(), 100);
    }

    #[test]
    fn test_remove_then_read_returns_none() {
        let mut bus = Bus::new();
        bus.insert(42i32);
        assert!(bus.read::<i32>().is_some());

        let removed = bus.remove::<i32>();
        assert_eq!(removed, Some(42));
        assert!(bus.read::<i32>().is_none());
    }

    #[test]
    fn test_is_empty_after_insertions_and_removals() {
        let mut bus = Bus::new();
        assert!(bus.is_empty());
        assert_eq!(bus.len(), 0);

        bus.insert(42i32);
        assert!(!bus.is_empty());
        assert_eq!(bus.len(), 1);

        bus.insert("hello".to_string());
        assert!(!bus.is_empty());
        assert_eq!(bus.len(), 2);

        bus.remove::<i32>();
        assert!(!bus.is_empty());
        assert_eq!(bus.len(), 1);

        bus.remove::<String>();
        assert!(bus.is_empty());
        assert_eq!(bus.len(), 0);
    }

    #[test]
    fn test_read_mut_modifies_value_in_place() {
        let mut bus = Bus::new();
        bus.insert(42i32);

        if let Some(value) = bus.read_mut::<i32>() {
            *value = 100;
        }

        assert_eq!(*bus.read::<i32>().unwrap(), 100);
    }

    #[test]
    fn test_multiple_types_coexist() {
        let mut bus = Bus::new();
        bus.insert(42i32);
        bus.insert(2.5f64);
        bus.insert("hello".to_string());
        bus.insert(true);

        assert!(bus.has::<i32>());
        assert!(bus.has::<f64>());
        assert!(bus.has::<String>());
        assert!(bus.has::<bool>());

        assert_eq!(*bus.read::<i32>().unwrap(), 42);
        assert_eq!(*bus.read::<f64>().unwrap(), 2.5);
        assert_eq!(bus.read::<String>().unwrap(), "hello");
        assert!(*bus.read::<bool>().unwrap());
    }

    #[test]
    fn bus_policy_violation_returns_none_instead_of_panic() {
        let mut bus = Bus::new();
        bus.insert(42i32);
        bus.insert("hello".to_string());
        bus.set_access_policy(
            "OnlyInt",
            Some(BusAccessPolicy::allow_only(vec![BusTypeRef::of::<i32>()])),
        );

        // read() should return None instead of panicking on policy violation
        assert!(bus.read::<String>().is_none());
        // has() should return false instead of panicking
        assert!(!bus.has::<String>());
        // Allowed type should still work
        assert_eq!(*bus.read::<i32>().unwrap(), 42);
        assert!(bus.has::<i32>());
    }

    #[test]
    fn get_cloned_returns_owned_copy() {
        let mut bus = Bus::new();
        bus.provide("hello".to_string());
        let cloned: String = bus.get_cloned::<String>().unwrap();
        assert_eq!(cloned, "hello");
        // Original still in bus
        assert_eq!(bus.read::<String>().unwrap(), "hello");
    }

    #[test]
    fn get_cloned_missing_returns_not_found() {
        let bus = Bus::new();
        let err = bus.get_cloned::<String>().unwrap_err();
        assert!(matches!(err, BusAccessError::NotFound { .. }));
    }

    #[test]
    fn get_cloned_policy_violation_returns_unauthorized() {
        let mut bus = Bus::new();
        bus.insert(42i32);
        bus.insert("hello".to_string());
        bus.set_access_policy(
            "OnlyInt",
            Some(BusAccessPolicy::allow_only(vec![BusTypeRef::of::<i32>()])),
        );
        let err = bus.get_cloned::<String>().unwrap_err();
        assert!(matches!(err, BusAccessError::Unauthorized { .. }));
        // Allowed type works
        assert_eq!(bus.get_cloned::<i32>().unwrap(), 42);
    }

    #[test]
    fn bus_policy_violation_remove_returns_none() {
        let mut bus = Bus::new();
        bus.insert("hello".to_string());
        bus.set_access_policy(
            "DenyString",
            Some(BusAccessPolicy::deny_only(vec![BusTypeRef::of::<String>()])),
        );

        // remove() should return None instead of panicking
        assert!(bus.remove::<String>().is_none());
    }

    #[test]
    fn parallel_fork_inherits_only_explicitly_shared_entries() {
        let mut parent = Bus::new();
        parent.provide_shared("request-context".to_string());
        parent.provide(42_i32);

        let branch = parent.fork_for_parallel();

        assert_ne!(branch.id, parent.id);
        assert_eq!(
            branch.read::<String>().map(String::as_str),
            Some("request-context")
        );
        assert!(branch.read::<i32>().is_none());
        assert_eq!(branch.len(), 1);
    }

    #[test]
    fn parallel_fork_inherited_values_are_read_only_and_local_writes_are_overlays() {
        let mut parent = Bus::new();
        parent.insert_shared("parent".to_string());
        let mut branch = parent.fork_for_parallel();

        let error = branch
            .get_mut::<String>()
            .expect_err("inherited entry must be read-only");
        assert!(matches!(error, BusAccessError::Unauthorized { .. }));
        assert!(branch.remove::<String>().is_none());

        branch.insert("branch".to_string());
        branch
            .get_mut::<String>()
            .expect("local overlay should be mutable")
            .push_str("-updated");
        assert_eq!(
            branch.read::<String>().map(String::as_str),
            Some("branch-updated")
        );
        assert_eq!(
            branch.remove::<String>(),
            Some("branch-updated".to_string())
        );
        assert_eq!(branch.read::<String>().map(String::as_str), Some("parent"));
        assert_eq!(parent.read::<String>().map(String::as_str), Some("parent"));
    }

    #[test]
    fn shared_parent_mutation_requires_unique_ownership() {
        let mut parent = Bus::new();
        parent.insert_shared(41_i32);

        parent
            .get_mut::<i32>()
            .map(|value| *value += 1)
            .expect("unaliased shared entry should be mutable");
        assert_eq!(parent.read::<i32>(), Some(&42));

        let branch = parent.fork_for_parallel();
        let error = parent
            .get_mut::<i32>()
            .expect_err("aliased shared entry must reject mutation");
        assert!(matches!(error, BusAccessError::Unauthorized { .. }));
        assert!(parent.remove::<i32>().is_none());
        assert_eq!(parent.read::<i32>(), Some(&42));

        drop(branch);
        assert_eq!(parent.remove::<i32>(), Some(42));
        assert!(parent.is_empty());
    }

    #[test]
    fn nested_parallel_fork_forwards_inherited_and_local_shared_entries() {
        let mut parent = Bus::new();
        parent.insert_shared("root".to_string());
        let mut branch = parent.fork_for_parallel();
        branch.insert_shared(7_i32);
        branch.insert(true);

        let nested = branch.fork_for_parallel();

        assert_eq!(nested.read::<String>().map(String::as_str), Some("root"));
        assert_eq!(nested.read::<i32>(), Some(&7));
        assert!(nested.read::<bool>().is_none());
        assert_eq!(nested.len(), 2);
    }
}
