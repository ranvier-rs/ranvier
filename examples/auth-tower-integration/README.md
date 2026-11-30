# Auth Tower Integration Example (Ecosystem Way)

**Alternative approach**: Tower Service layer integration for authentication.

---

## What This Example Demonstrates

This example shows **how to integrate Tower middleware with Ranvier** for authentication:

1. **Tower HTTP middleware** (`tower-http::auth::AsyncRequireAuthorizationLayer`)
2. **Custom `AsyncAuthorizeRequest` implementation** (high-level API)
3. **Manual Layer + Service implementation** (low-level, educational)
4. **Tower + Ranvier integration pattern** (Tower validates, Ranvier handles business logic)
5. **Request extensions** (Tower stores `AuthContext` in `request.extensions()`, not Bus)

---

## Verified boundary

`cargo run` sends a signed demo request and an unauthenticated request through
the actual JWT Tower layer and Axon adapter. It does not start an HTTP server.
The adapter transfers verified request extensions into a fresh Bus. The binary
tests traverse both actual Tower services and verify that denied
requests never call the inner domain service. Both implementations reject
duplicate credentials, blank subjects and blank verifier secrets and return a
fixed 401 response. The manual service preserves the readiness-polled instance.

Run `cargo test -p auth-tower-integration --locked` for those tests. Local Axon
execution explicitly accepts only Unpersisted reports with complete cleanup;
it does not establish durable success. A production adapter must transfer the
verified request extensions to a fresh Bus and choose an explicit durability
policy. The composition sketches below require a concrete adapter and the
corresponding Tower HTTP features; they are not runnable server examples.

## Why Tower Integration? (Ecosystem Way)

### ✅ **Ecosystem Compatibility**

Leverage battle-tested `tower-http` middleware without modification:

<!-- docs-snippet
use std::time::Duration;
use http::StatusCode;
use tower::ServiceBuilder;
#[derive(Clone)]
struct ranvier_adapter;
fn jwt_auth_layer(secret: String) -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
fn _example(secret: String) {
@@block@@
}
-->

```rust
use tower::ServiceBuilder;
use tower_http::{cors::CorsLayer, trace::TraceLayer, timeout::TimeoutLayer};

// ranvier_adapter: the Axon adapter service in src/adapter.rs (AxonService)
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(TraceLayer::new_for_http())
    .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(30)))
    .layer(jwt_auth_layer(secret))  // Your custom auth layer
    .service(ranvier_adapter);
```

**Benefits**:
- **Reuse existing layers**: CORS, Trace, Timeout, RateLimit, Compression
- **No reinvention**: Don't rewrite what Tower already does well
- **Proven in production**: Tower powers many Rust web services

### ✅ **Team Knowledge Transfer**

If your team already knows Tower, minimal learning curve:

See the complete `AsyncAuthorizeRequest<B>` implementation in
[`src/tower_auth.rs`](src/tower_auth.rs). It returns a future containing either
the request with verified identity or the fixed unauthorized response.

**Benefits**:
- **Familiar patterns**: Team experience with Tower is directly applicable
- **Less training**: No need to learn Ranvier auth patterns for Tower-based auth
- **Gradual migration**: Keep Tower auth while adding Ranvier for business logic

### ✅ **Gradual Migration Path**

If you have an existing Tower app, migrate incrementally:

**Stage 1**: Keep Tower for HTTP concerns (CORS, auth, trace)
<!-- docs-snippet
use tower::ServiceBuilder;
#[derive(Clone)]
struct ranvier_adapter;
#[derive(Clone)]
struct existing_tower_app;
fn _example(cors_layer: tower_http::cors::CorsLayer, jwt_auth_layer: tower::layer::util::Identity) {
@@block@@
}
-->

```rust
let service = ServiceBuilder::new()
    .layer(cors_layer)
    .layer(jwt_auth_layer)
    .service(existing_tower_app);  // Still pure Tower
```

**Stage 2**: Add Ranvier for new business logic
<!-- docs-snippet
use tower::ServiceBuilder;
#[derive(Clone)]
struct ranvier_adapter;
#[derive(Clone)]
struct existing_tower_app;
fn _example(cors_layer: tower_http::cors::CorsLayer, jwt_auth_layer: tower::layer::util::Identity) {
@@block@@
}
-->

```rust
// ranvier_adapter: the Axon adapter service in src/adapter.rs (AxonService)
let service = ServiceBuilder::new()
    .layer(cors_layer)
    .layer(jwt_auth_layer)
    .service(ranvier_adapter);  // New endpoints use Ranvier
```

**Stage 3**: Gradually move business logic to Ranvier transitions
<!-- docs-snippet ignore pseudo: before/after outline with `{ ... }` bodies and placeholder types -->

```rust
// Old: Tower Service
async fn handler(req: Request) -> Response { ... }

// New: Ranvier Transition
#[transition]
async fn handler(input: Req, res: &(), bus: &mut Bus) -> Outcome<Resp, E> { ... }
```

---

## Trade-offs

### **Pros** ✅

- **Reuse Tower ecosystem**: CORS, Trace, Timeout, RateLimit, Compression
- **Team knowledge**: Existing Tower experience is directly applicable
- **Battle-tested**: Tower middleware is proven in production
- **Gradual migration**: Keep Tower auth while adding Ranvier incrementally

### **Cons** ❌

- **Not visualized in Schematic**: Tower layers are opaque in Ranvier's `schematic.json`
  - You can't see auth flow in VSCode Circuit view
  - Debugging requires understanding Tower middleware chain

- **AuthContext not in Bus**: Tower stores context in `request.extensions()`
  - Requires adapter to extract from extensions → put in Bus
  - Transitions can't directly access `AuthContext` from Bus (unless adapter does it)

- **More boilerplate**: Custom Tower layers require more code than Ranvier transitions
  - Low-level: 150+ lines for manual Layer + Service
  - High-level: 50+ lines for `AuthorizeRequest` implementation
  - Compare with Ranvier transition: 20 lines

---

## When to Use This Approach

**Choose Tower integration** if:
- You have an **existing Tower app** and want to add Ranvier gradually
- Your team **already knows Tower** and wants to leverage that knowledge
- You need **specific Tower middleware** that Ranvier doesn't provide (e.g., custom CORS, rate limiting)
- You're **migrating from another Rust web framework** (actix-web, axum) that uses Tower

**Choose pure Ranvier** (`examples/auth-transition/`) if:
- You're **starting a new project** and want full Ranvier benefits
- You want **Schematic visualization** of auth flow in VSCode
- You prefer **Bus-based context propagation** (type-safe, explicit)
- You want **easier testing** (unit test transitions independently)

**See comparison**: [`docs/guides/auth-comparison.md`](../../docs/guides/auth-comparison.md)

---

## How to Run

### 1. Build

```bash
cd examples/auth-tower-integration
cargo build
```

### 2. Run the example

```bash
cargo run
```

The example will demonstrate:
- ✅ Valid admin token → Tower validates, Ranvier handles request → Success
- ❌ Invalid token → Tower rejects (returns 401) → Never reaches Ranvier

### 3. (Optional) Set custom JWT secret

```bash
export JWT_SECRET="your-secret-key"
cargo run
```

---

## Expected Output

```
INFO Starting auth-tower-integration example (Tower + Ranvier)
INFO Tower auth layer configured (JWT validation)
INFO Ranvier pipeline configured (business logic)

In production, you'd wrap this with Tower ServiceBuilder:
  ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(jwt_auth_layer(secret))
    .service(ranvier_adapter)

=== Demo Execution ===

Scenario 1: Tower validates token, Ranvier handles request
INFO User authenticated successfully (Tower verified token), user_id="alice"
✅ Success: {"message":"Hello, alice! (Verified by Tower)","user_id":"alice","roles":["admin","user"],"timestamp":"2026-03-11T...","verified_by":"Tower middleware"}

Scenario 2: Tower rejects invalid token (doesn't reach Ranvier)
  In production, Tower returns 401 before calling Ranvier
  Ranvier pipeline never executes
```

---

## Code Structure

```
examples/auth-tower-integration/
├── Cargo.toml          # Dependencies (ranvier, tower, tower-http, jsonwebtoken)
├── src/
│   ├── main.rs         # Tower + Ranvier integration pattern
│   ├── tower_auth.rs   # Two Tower auth implementations (high-level + low-level)
│   └── auth.rs         # AuthContext, AuthError, JWT validation
├── README.md           # This file
├── README.ko.md        # Korean version
└── .env.example        # JWT secret example
```

### Two Tower Integration Approaches

This example demonstrates **two ways** to integrate Tower auth:

#### **Option A: Manual Layer + Service (Educational)**

Low-level implementation showing Tower internals:

<!-- docs-snippet excerpt ranvier/examples/auth-tower-integration/src/tower_auth.rs -->

```rust
#[derive(Clone)]
#[allow(dead_code)]
pub struct AuthLayer {
    pub secret: String,
}

// ...

impl<S> Layer<S> for AuthLayer {
    type Service = AuthService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        AuthService {
            inner,
            secret: self.secret.clone(),
        }
    }
}

#[derive(Clone)]
#[allow(dead_code)]
pub struct AuthService<S> {
    inner: S,
    secret: String,
}

impl<S, ReqBody, ResBody> Service<Request<ReqBody>> for AuthService<S>
where
    S: Service<Request<ReqBody>, Response = Response<ResBody>> + Clone + Send + 'static,
    S::Future: Send + 'static,
    ReqBody: Send + 'static,
    ResBody: Default + From<String> + Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Self::Response, Self::Error>> + Send>,
    >;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut req: Request<ReqBody>) -> Self::Future {
        let secret = self.secret.clone();
        let replacement = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, replacement);

        Box::pin(async move {
            let auth_ctx = match authenticate(&req, &secret) {
                Ok(context) => context,
                Err(()) => return Ok(unauthorized()),
            };

            // JWT validated: store AuthContext in request extensions
            req.extensions_mut().insert(auth_ctx);
            inner.call(req).await
        })
    }
}
```

**When to use**: Educational purposes, full control over request/response flow.

#### **Option B: AuthorizeRequest Trait (Recommended)**

High-level API using `tower-http::auth::RequireAuthorizationLayer`:

<!-- docs-snippet excerpt ranvier/examples/auth-tower-integration/src/tower_auth.rs -->

```rust
#[derive(Clone)]
pub struct JwtAuthorizer {
    pub secret: String,
}

impl<B> AsyncAuthorizeRequest<B> for JwtAuthorizer
where
    B: Send + 'static,
{
    type RequestBody = B;
    type ResponseBody = String;
    type Future = std::future::Ready<Result<Request<B>, Response<Self::ResponseBody>>>;

    fn authorize(&mut self, mut request: Request<B>) -> Self::Future {
        let auth_ctx = match authenticate(&request, &self.secret) {
            Ok(context) => context,
            Err(()) => return std::future::ready(Err(unauthorized())),
        };

        // Store AuthContext in request extensions for downstream use
        request.extensions_mut().insert(auth_ctx);

        std::future::ready(Ok(request))
    }
}

// ...

pub fn jwt_auth_layer(secret: String) -> AsyncRequireAuthorizationLayer<JwtAuthorizer> {
    AsyncRequireAuthorizationLayer::new(JwtAuthorizer { secret })
}
```

**When to use**: Production (recommended), less boilerplate, easier to maintain.

---

## Next Steps

### Extend This Example

1. **Add CORS layer**
   <!-- docs-snippet
   use std::time::Duration;
   use http::StatusCode;
   use tower::ServiceBuilder;
   #[derive(Clone)]
   struct ranvier_adapter;
   fn jwt_auth_layer(secret: String) -> tower::layer::util::Identity {
       tower::layer::util::Identity::new()
   }
   fn _example(secret: String) {
   @@block@@
   }
   -->

   ```rust
   use tower_http::cors::CorsLayer;

   // ranvier_adapter: the Axon adapter service in src/adapter.rs (AxonService)
   let service = ServiceBuilder::new()
       .layer(CorsLayer::permissive())
       .layer(jwt_auth_layer(secret))
       .service(ranvier_adapter);
   ```

2. **Add request tracing**
   <!-- docs-snippet
   use std::time::Duration;
   use http::StatusCode;
   use tower::ServiceBuilder;
   #[derive(Clone)]
   struct ranvier_adapter;
   fn jwt_auth_layer(secret: String) -> tower::layer::util::Identity {
       tower::layer::util::Identity::new()
   }
   fn _example(secret: String) {
   @@block@@
   }
   -->

   ```rust
   use tower_http::trace::TraceLayer;

   // ranvier_adapter: the Axon adapter service in src/adapter.rs (AxonService)
   let service = ServiceBuilder::new()
       .layer(TraceLayer::new_for_http())
       .layer(jwt_auth_layer(secret))
       .service(ranvier_adapter);
   ```

3. **Add rate limiting** (using `tower::limit::RateLimitLayer`)
   <!-- docs-snippet
   use http::StatusCode;
   use tower::ServiceBuilder;
   #[derive(Clone)]
   struct ranvier_adapter;
   fn jwt_auth_layer(secret: String) -> tower::layer::util::Identity {
       tower::layer::util::Identity::new()
   }
   fn _example(secret: String) {
   @@block@@
   }
   -->

   ```rust
   use tower::limit::RateLimitLayer;
   use std::time::Duration;

   // ranvier_adapter: the Axon adapter service in src/adapter.rs (AxonService)
   let service = ServiceBuilder::new()
       .layer(RateLimitLayer::new(100, Duration::from_secs(60)))
       .layer(jwt_auth_layer(secret))
       .service(ranvier_adapter);
   ```

4. **Add timeout protection**
   <!-- docs-snippet
   use std::time::Duration;
   use http::StatusCode;
   use tower::ServiceBuilder;
   #[derive(Clone)]
   struct ranvier_adapter;
   fn jwt_auth_layer(secret: String) -> tower::layer::util::Identity {
       tower::layer::util::Identity::new()
   }
   fn _example(secret: String) {
   @@block@@
   }
   -->

   ```rust
   use tower_http::timeout::TimeoutLayer;

   // ranvier_adapter: the Axon adapter service in src/adapter.rs (AxonService)
   let service = ServiceBuilder::new()
       .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(30)))
       .layer(jwt_auth_layer(secret))
       .service(ranvier_adapter);
   ```

### Compare Approaches

- **Pure Ranvier approach**: See [`examples/auth-transition/`](../auth-transition/)
  - Demonstrates Transition-based auth (recommended for new projects)
  - Bus-based context propagation, Schematic visualization, easier testing

- **Detailed comparison**: See [`docs/guides/auth-comparison.md`](../../docs/guides/auth-comparison.md)
  - Feature comparison table
  - Performance analysis
  - Migration paths (Tower → Ranvier, Ranvier → Tower)
  - When to use which approach

### Production Considerations

When deploying to production:

1. **Use environment variables** for JWT secret (never hardcode)
2. **Add HTTPS** to prevent token interception (use TLS termination at load balancer)
3. **Token revocation** (blacklist/database check in Tower middleware)
4. **Token expiration** (short-lived access tokens: 15 minutes, long-lived refresh: 7 days)
5. **Rate limiting** (prevent brute-force attacks on auth endpoints)
6. **CORS configuration** (if serving web clients from different domains)
7. **Metrics** (track auth success/failure rates with `tower-http::metrics`)
8. **Alerting** (unusual auth patterns, high failure rates)

---

## Related Documentation

- [PHILOSOPHY.md](../../PHILOSOPHY.md) — "Opinionated Core, Flexible Edges" principle
- [DESIGN_PRINCIPLES.md](../../DESIGN_PRINCIPLES.md) — Architecture decision records
- [docs/guides/auth-comparison.md](../../docs/guides/auth-comparison.md) — Tower vs Ranvier auth comparison
- [`examples/auth-transition/`](../auth-transition/) — Pure Ranvier approach (recommended)

---

## License

This example is part of the Ranvier project and follows the same license.
