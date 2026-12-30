use crate::body::BoxError;
use crate::contract::{Answer, Contract, TypeSchema};
use crate::endpoint::{Endpoint, caught};
use crate::etag::Known;
use crate::policy::{AnyPolicy, Call, Inner, Link, Require, Way, call, layered};
use crate::{FromRequest, Policy, Reply, Request, Response};
use bytes::Bytes;
use http::{Method, Uri};
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;
use tower_layer::Layer;
use tower_service::Service;

/// An async function whose arguments are [`FromRequest`] and whose result is a
/// [`Reply`]. `Args` only tells functions with different arguments apart.
#[diagnostic::on_unimplemented(
    message = "this is not a handler for routes with the state `{S}`",
    note = "a handler is an async function with up to eight arguments; each of them implements `FromRequest<{S}>`, and what it returns `Reply`"
)]
pub trait Handler<S, Args>: Clone + Send + Sync + 'static {
    /// Adds what the arguments read, and what the function can answer.
    fn describe(contract: &mut Contract);

    /// Takes the arguments out of the request, from left to right, and calls
    /// the function.
    fn call(
        self,
        request: Request,
        state: Arc<S>,
    ) -> impl Future<Output = Response> + Send + 'static;
}

/// Whoever asks is asked first: otherwise a stranger learns what the body should be, and has it
/// read.
fn argument<S, T: FromRequest<S>>(contract: &mut Contract) {
    let asks_who = |contract: &Contract| {
        let mut statuses = contract.answers.iter().filter_map(|answer| answer.status);
        !contract.security.is_empty() || statuses.any(|status| status == 401)
    };
    let is_late = contract.body.is_some() && !asks_who(contract);
    T::describe(contract);
    assert!(
        !is_late || !asks_who(contract),
        "the arguments for {} have who asks after the body: it belongs before it",
        contract.path
    );
}

macro_rules! handler {
    ($($arg:ident)*) => {
        #[allow(non_snake_case, unused_mut, unused_variables)]
        impl<S, F, Fut, R, $($arg,)*> Handler<S, ($($arg,)*)> for F
        where
            S: Send + Sync + 'static,
            F: Fn($($arg),*) -> Fut + Clone + Send + Sync + 'static,
            Fut: Future<Output = R> + Send + 'static,
            R: Reply + 'static,
            $($arg: FromRequest<S>,)*
        {
            fn describe(contract: &mut Contract) {
                $(argument::<S, $arg>(contract);)*
                R::describe(contract);
                Known::describe(contract);
            }

            async fn call(self, mut request: Request, state: Arc<S>) -> Response {
                let known = Known::of(&request);
                $(let $arg = match $arg::take(&mut request, &state).await {
                    Ok(value) => value,
                    Err(response) => return response,
                };)*
                known.or(self($($arg),*).await.into_response())
            }
        }
    };
}
handler!();
handler!(T1);
handler!(T1 T2);
handler!(T1 T2 T3);
handler!(T1 T2 T3 T4);
handler!(T1 T2 T3 T4 T5);
handler!(T1 T2 T3 T4 T5 T6);
handler!(T1 T2 T3 T4 T5 T6 T7);
handler!(T1 T2 T3 T4 T5 T6 T7 T8);

/// A path, with what clients should know of the route besides its types.
///
/// Where nothing is to be said, the path alone is enough.
///
/// ```
/// use ranvier_http::{Json, Path, Problem, Route, Routes};
///
/// async fn stock(Path(name): Path<String>) -> Result<Json<u32>, Problem> {
///     match name.as_str() {
///         "tea" => Ok(Json(3)),
///         _ => Err(Problem::new(404, "nobody has heard of that")),
///     }
/// }
///
/// let route = Route::new("/stock/{name}")
///     .id("stock")
///     .summary("How much there is")
///     .refuses(404, "there is no such thing");
/// let routes: Routes<()> = Routes::new().get(route, stock);
/// let contract = &routes.contracts()[0];
/// assert_eq!(contract.path, "/stock/{name}");
/// ```
#[derive(Clone, Debug)]
pub struct Route(Contract);

impl Route {
    /// A path begins with `/`. A part of it can be a parameter, `{id}`, and the
    /// last one everything that follows, `{*rest}`.
    pub fn new(path: impl Into<String>) -> Self {
        Self(Contract {
            path: path.into(),
            ..Contract::default()
        })
    }

    /// The name of the operation, which generated clients use for their functions.
    #[must_use]
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.0.id = Some(id.into());
        self
    }

    /// What it does, in a few words.
    #[must_use]
    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.0.summary = Some(summary.into());
        self
    }

    /// What it does, in more words, as Markdown.
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.0.description = Some(description.into());
        self
    }

    /// A group it belongs to. There can be several.
    #[must_use]
    pub fn tag(mut self, tag: impl Into<String>) -> Self {
        self.0.tags.push(tag.into());
        self
    }

    /// Clients should not use it any more.
    #[must_use]
    pub fn deprecated(mut self) -> Self {
        self.0.deprecated = true;
        self
    }

    /// It is not for clients, and not in the documents for them.
    #[must_use]
    pub fn internal(mut self) -> Self {
        self.0.internal = true;
        self
    }

    /// It can answer with a [`Problem`](crate::Problem) of this status. The type of
    /// the handler says only that there may be one.
    ///
    /// # Panics
    ///
    /// If `status` is not one of HTTP: 100 to 999.
    #[must_use]
    pub fn refuses(mut self, status: u16, description: impl Into<String>) -> Self {
        self.0.refuses(status, description);
        self
    }

    /// It can answer this, which the type of the handler does not say.
    #[must_use]
    pub fn answers(mut self, answer: Answer) -> Self {
        self.0.answers(answer);
        self
    }
}

impl<P: Into<String>> From<P> for Route {
    fn from(path: P) -> Self {
        Self::new(path)
    }
}

/// A policy or a layer, from the outside to the inside.
enum Around<S> {
    Policy(Arc<dyn AnyPolicy<S>>),
    Layer(Arc<dyn Link>),
}

impl<S> Clone for Around<S> {
    fn clone(&self) -> Self {
        match self {
            Self::Policy(policy) => Self::Policy(policy.clone()),
            Self::Layer(layer) => Self::Layer(layer.clone()),
        }
    }
}

impl<S> Around<S> {
    fn with_state(&self, state: &Arc<S>) -> Arc<dyn Link> {
        match self {
            Self::Policy(policy) => policy.clone().with_state(state),
            Self::Layer(layer) => layer.clone(),
        }
    }
}

/// Makes a handler of one that has no state yet. The number is that of the parts
/// in front of a borrowed service.
type Bind<S> = Arc<dyn Fn(&Arc<S>, usize) -> Call + Send + Sync>;

impl<S> Clone for Entry<S> {
    fn clone(&self) -> Self {
        Self {
            contract: self.contract.clone(),
            around: self.around.clone(),
            call: self.call.clone(),
            below: self.below,
        }
    }
}

struct Entry<S> {
    contract: Contract,
    /// What the groups inside of this one have put around it.
    around: Vec<Around<S>>,
    call: Bind<S>,
    /// How many parts of the path are in front of it, if it is a borrowed service.
    below: Option<usize>,
}

/// Which handler answers what, and what is done around them.
///
/// A request goes through these in this order, and its answer back:
///
/// 1. the [layers](Self::layer), in the order they are written;
/// 2. the search for the route;
/// 3. the [policies](Self::policy), those of the outer group first, and in the order
///    they are written;
/// 4. the arguments of the handler, from left to right, and the handler.
///
/// The layers of a group that was [nested](Self::nest) come just before the policies
/// of that group. Policies and layers are around all routes of their group, wherever
/// between them they are written.
pub struct Routes<S> {
    entries: Vec<Entry<S>>,
    /// The entries of every path.
    find: matchit::Router<Vec<usize>>,
    layers: Vec<Arc<dyn Link>>,
    policies: Vec<Arc<dyn AnyPolicy<S>>>,
}

impl<S> Default for Routes<S> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            find: matchit::Router::new(),
            layers: Vec::new(),
            policies: Vec::new(),
        }
    }
}

impl<S> fmt::Debug for Routes<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut routes = f.debug_set();
        for Entry { contract, .. } in &self.entries {
            routes.entry(&format_args!("{}", Named(contract)));
        }
        routes.finish()
    }
}

struct Named<'a>(&'a Contract);

impl fmt::Display for Named<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let method = self
            .0
            .method
            .as_ref()
            .map_or("any method of", Method::as_str);
        write!(f, "{method} {}", self.0.path)
    }
}

impl<S: Send + Sync + 'static> Routes<S> {
    /// No routes yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Answers `GET`, and `HEAD` without the body.
    ///
    /// # Panics
    ///
    /// If the path does not begin with `/`, there is an answer for it already, or
    /// two arguments take the body. So does every other method. `/orders/new` and
    /// `/orders/{id}` can be there together: a name that is written out comes first.
    #[must_use]
    pub fn get<Args, H: Handler<S, Args>>(self, route: impl Into<Route>, handler: H) -> Self {
        self.on(Method::GET, route, handler)
    }

    /// Answers `POST`.
    #[must_use]
    pub fn post<Args, H: Handler<S, Args>>(self, route: impl Into<Route>, handler: H) -> Self {
        self.on(Method::POST, route, handler)
    }

    /// Answers `PUT`.
    #[must_use]
    pub fn put<Args, H: Handler<S, Args>>(self, route: impl Into<Route>, handler: H) -> Self {
        self.on(Method::PUT, route, handler)
    }

    /// Answers `PATCH`.
    #[must_use]
    pub fn patch<Args, H: Handler<S, Args>>(self, route: impl Into<Route>, handler: H) -> Self {
        self.on(Method::PATCH, route, handler)
    }

    /// Answers `DELETE`.
    #[must_use]
    pub fn delete<Args, H: Handler<S, Args>>(self, route: impl Into<Route>, handler: H) -> Self {
        self.on(Method::DELETE, route, handler)
    }

    /// Answers any other method.
    #[must_use]
    pub fn on<Args, H: Handler<S, Args>>(
        self,
        method: Method,
        route: impl Into<Route>,
        handler: H,
    ) -> Self {
        self.handle(Some(method), route.into(), handler)
    }

    /// Answers every method that has no handler of its own here. With the path
    /// `/{*rest}` it answers whatever has no other route but `/`.
    #[must_use]
    pub fn any<Args, H: Handler<S, Args>>(self, route: impl Into<Route>, handler: H) -> Self {
        self.handle(None, route.into(), handler)
    }

    fn handle<Args, H: Handler<S, Args>>(
        mut self,
        method: Option<Method>,
        Route(mut contract): Route,
        handler: H,
    ) -> Self {
        contract.method = method;
        H::describe(&mut contract);
        self.add(Entry {
            contract,
            around: Vec::new(),
            below: None,
            call: Arc::new(move |state, _| {
                let (handler, state) = (handler.clone(), state.clone());
                Box::new(move |request| {
                    Box::pin(caught(handler.clone().call(request, state.clone())))
                })
            }),
        });
        self
    }

    /// Gives everything below `prefix` to a borrowed service, for example one that
    /// serves files. It gets the path without the prefix, and without those of the
    /// groups it is in. One for `/`, such as a gRPC server, gets all that has no
    /// route of its own.
    ///
    /// The policies here are around it, and its contract is
    /// [internal](Contract::internal).
    ///
    /// # Panics
    ///
    /// If the prefix does not begin with `/`, or there is an answer for something
    /// below it already.
    #[must_use]
    pub fn service<T, B>(mut self, prefix: &str, service: T) -> Self
    where
        T: Service<Request, Response = http::Response<B>, Error: Into<BoxError>, Future: Send>
            + Clone
            + Send
            + Sync
            + 'static,
        B: http_body::Body<Data = Bytes, Error: Into<BoxError>> + Send + 'static,
    {
        let prefix = prefix.trim_end_matches('/');
        let parts = prefix.matches('/').count();
        let paths = [
            prefix,
            &format!("{prefix}/"),
            &format!("{prefix}/{{*rest}}"),
        ];
        for path in paths.into_iter().filter(|path| !path.is_empty()) {
            let service = service.clone();
            self.add(Entry {
                contract: Route::new(path).internal().0,
                around: Vec::new(),
                below: Some(parts),
                call: Arc::new(move |_, below| {
                    let service = service.clone();
                    Box::new(move |mut request| {
                        strip(request.uri_mut(), below);
                        Box::pin(caught(call(service.clone(), request)))
                    })
                }),
            });
        }
        self
    }

    /// The routes of a group below `prefix`, with its policies and its layers. With
    /// the prefix `/` they are where they were.
    ///
    /// # Panics
    ///
    /// If the prefix does not begin with `/`, or there is an answer for one of them
    /// already.
    #[must_use]
    pub fn nest(mut self, prefix: &str, routes: Self) -> Self {
        assert!(
            prefix.starts_with('/'),
            "the prefix {prefix:?} has no / at its beginning"
        );
        let prefix = prefix.trim_end_matches('/');
        let layers = routes.layers.into_iter().map(Around::Layer);
        let policies = routes.policies.into_iter().map(Around::Policy);
        let around: Vec<_> = layers.chain(policies).collect();
        for mut entry in routes.entries {
            entry.around.splice(..0, around.iter().cloned());
            entry.below = entry.below.map(|it| it + prefix.matches('/').count());
            // The `/` of the group is the prefix itself.
            if entry.contract.path != "/" || prefix.is_empty() {
                entry.contract.path.insert_str(0, prefix);
            } else {
                entry.contract.path = prefix.to_owned();
                if entry.below.is_some() {
                    // A service has everything below it.
                    let mut slash = entry.clone();
                    slash.contract.path.push('/');
                    self.add(slash);
                }
            }
            self.add(entry);
        }
        self
    }

    /// Calls the handlers of this group only if a `G` can be taken out of the
    /// request. It is the first of what they ask for as an argument, and an argument
    /// of the same type is not taken again if it is [kept](FromRequest::keep).
    #[must_use]
    pub fn require<G: FromRequest<S>>(self) -> Self {
        self.policy(Require::<G>(PhantomData))
    }

    /// Does something around the handlers of this group, see [`Policy`].
    #[must_use]
    pub fn policy(mut self, policy: impl Policy<S>) -> Self {
        self.policies.push(Arc::new(policy));
        self
    }

    /// What an application for people with a browser should have around all of it:
    /// [`SafeHeaders`](crate::SafeHeaders), [`OwnSite`](crate::OwnSite), and a
    /// [`TimeLimit`](crate::TimeLimit) of 30 seconds, in this order. If you need one of them
    /// in another way, write them yourself.
    #[must_use]
    pub fn recommended(self) -> Self {
        self.policy(crate::SafeHeaders::new())
            .policy(crate::OwnSite::only())
            .policy(crate::TimeLimit(std::time::Duration::from_secs(30)))
    }

    /// Puts a borrowed layer of `tower` around this group, such as one that
    /// compresses. If the group is not nested, it is around all that the server
    /// answers, also around what has no route.
    ///
    /// It does not know the contract: what it answers itself is in no document.
    #[must_use]
    pub fn layer<L, B>(mut self, layer: L) -> Self
    where
        L: Layer<Inner>,
        L::Service: Service<Request, Response = http::Response<B>, Error: Into<BoxError>, Future: Send>
            + Clone
            + Send
            + Sync
            + 'static,
        B: http_body::Body<Data = Bytes, Error: Into<BoxError>> + Send + 'static,
    {
        self.layers.push(layered(&layer));
        self
    }

    fn add(&mut self, entry: Entry<S>) {
        let Contract { method, path, .. } = &entry.contract;
        assert!(
            path.starts_with('/'),
            "the path {path:?} has no / at its beginning"
        );
        let names = names(path);
        for (index, name) in names.iter().enumerate() {
            assert!(
                !names[..index].contains(name),
                "the path {path:?} has two parameters {name:?}"
            );
        }
        let index = self.entries.len();
        // The same path: another one that fits the same requests is an error below.
        let same = |known: &&usize| self.entries[**known].contract.path == *path;
        let known = self.find.at_mut(path).ok().map(|found| found.value);
        match known.filter(|known| known.first().as_ref().is_some_and(same)) {
            Some(known) => {
                let mut known_ones = known.iter().map(|known| &self.entries[*known].contract);
                assert!(
                    known_ones.all(|known| known.method != *method),
                    "{} has two handlers",
                    Named(&entry.contract)
                );
                known.push(index);
            }
            None => {
                if let Err(error) = self.find.insert(path, vec![index]) {
                    panic!("the path {path:?} cannot be used: {error}");
                }
            }
        }
        self.entries.push(entry);
    }

    /// What the routes promise, with what the policies around them add. The state is
    /// not needed for that, nor what it would connect to: a document can be made of
    /// them wherever the program is built.
    ///
    /// # Panics
    ///
    /// If a policy and the handler both take the body of the request, or a
    /// [`Path`](crate::Path) asks for a parameter that the path does not have, or the
    /// type in a [`Query`](crate::Query) or a [`Multipart`](crate::Multipart) is not an
    /// object.
    pub fn contracts(&self) -> Vec<Contract> {
        self.entries
            .iter()
            .map(|entry| self.contract(entry))
            .collect()
    }

    fn contract(&self, entry: &Entry<S>) -> Contract {
        // Whatever reads the body second is named with the route.
        let mut contract = entry.contract.clone();
        for policy in &self.policies {
            policy.describe(&mut contract);
        }
        for around in &entry.around {
            if let Around::Policy(policy) = around {
                policy.describe(&mut contract);
            }
        }
        let names = names(&contract.path);
        for params in &contract.path_params {
            if let Some(name) = missing(params, &names) {
                panic!("{} has no parameter {name}", Named(&contract));
            }
        }
        let is_named = contract.query_params.iter().all(has_names);
        assert!(
            is_named,
            "{} reads a query without the names in it",
            Named(&contract)
        );
        let form = contract.body.as_ref();
        let form = form.filter(|body| body.media_type == "multipart/form-data");
        let is_named = form.and_then(|form| form.schema.as_ref());
        assert!(
            is_named.is_none_or(has_names),
            "{} reads a form without the names in it",
            Named(&contract)
        );
        contract
    }

    /// Everything that can answer requests, with the resources of the application.
    ///
    /// # Panics
    ///
    /// As [`contracts`](Self::contracts).
    pub fn with_state(self, state: Arc<S>) -> Endpoint {
        let contracts = self.contracts();
        let policies: Vec<_> = self.policies.iter().cloned().map(Around::Policy).collect();
        let bind = |around: &[Around<S>]| -> Vec<_> {
            around.iter().map(|it| it.with_state(&state)).collect()
        };
        let ways = self.entries.into_iter().zip(contracts);
        let ways = ways.map(|(entry, contract)| Way {
            links: [bind(&policies), bind(&entry.around)].concat(),
            end: (entry.call)(&state, entry.below.unwrap_or_default()),
            contract: Some(contract),
        });
        Endpoint::new(self.layers, bind(&policies), ways.collect(), self.find)
    }
}

impl From<Routes<()>> for Endpoint {
    fn from(routes: Routes<()>) -> Self {
        routes.with_state(Arc::new(()))
    }
}

/// The names of the parameters in a path. `{{` is a brace.
fn names(path: &str) -> Vec<String> {
    let path = path.replace("{{", "").replace("}}", "");
    let parts = path.split('{').skip(1);
    let names = parts.filter_map(|part| part.split_once('}'));
    names
        .map(|(name, _)| name.trim_start_matches('*').to_owned())
        .collect()
}

/// What a type asks for and the path does not have.
fn missing(params: &TypeSchema, names: &[String]) -> Option<String> {
    let list = |key: &str| params.schema.get(key)?.as_array();
    if let Some(items) = list("prefixItems") {
        return (items.len() != names.len()).then(|| format!("for each of {} values", items.len()));
    }
    let required = list("required").into_iter().flatten();
    let required = required.filter_map(|name| name.as_str());
    let is_object = params.schema.get("properties").is_some();
    if !is_object {
        let kind = params.schema.get("type").and_then(|kind| kind.as_str());
        let is_one = matches!(kind, Some("string" | "integer" | "number" | "boolean"));
        return match names.len() {
            0 => Some("at all".to_owned()),
            1 => None,
            _ => is_one.then(|| "that is the only one".to_owned()),
        };
    }
    let mut absent = required.filter(|name| names.iter().all(|it| it != name));
    absent.next().map(|name| format!("{name:?}"))
}

/// Whether it can be read of a query: a number alone, a list or an option cannot.
fn has_names(params: &TypeSchema) -> bool {
    let is_null = |schema: &serde_json::Value| schema["type"] == "null";
    let ways = params.schema.get("anyOf").and_then(|ways| ways.as_array());
    let kind = params.schema.get("type");
    kind.is_none_or(|kind| kind == "object" || kind == "null")
        && !ways.is_some_and(|ways| ways.iter().any(is_null))
}

/// Leaves out the first parts of the path.
fn strip(uri: &mut Uri, count: usize) {
    if count == 0 {
        return;
    }
    let path = uri.path();
    let rest = path.match_indices('/').nth(count);
    let rest = rest.map_or("/", |(at, _)| &path[at..]);
    let whole = match uri.query() {
        Some(query) => format!("{rest}?{query}"),
        None => rest.to_owned(),
    };
    let mut parts = uri.clone().into_parts();
    parts.path_and_query = whole.parse().ok();
    if let Ok(stripped) = Uri::from_parts(parts) {
        *uri = stripped;
    }
}
