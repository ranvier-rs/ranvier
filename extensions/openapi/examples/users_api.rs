//! An API whose OpenAPI document, and through it the TypeScript types of its
//! frontend, come from the routes.
//!
//! `cargo run -p ranvier-openapi --example users_api` prints the document. The
//! copy next to this file is compared by `tests/users_api.rs`; write it with
//! `UPDATE_OPENAPI=1 cargo test -p ranvier-openapi`.

use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
use ranvier_openapi::prelude::*;
use ranvier_runtime::Axon;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// An account of the service.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: u32,
    pub display_name: String,
    /// Not set for accounts without a mailbox.
    pub email: Option<String>,
    #[serde(default)]
    pub roles: Vec<Role>,
    pub address: Address,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    Member,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Address {
    pub city: String,
    pub zip: Option<String>,
}

/// One page of a list. The name says of what, because pages of different items
/// are different types to a client.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "{T}Page")]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: u32,
}

/// A unit and the units below it.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Department {
    pub name: String,
    pub children: Vec<Department>,
}

/// What happened to an account.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Event {
    Created { by: String },
    RoleChanged { from: Role, to: Role },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct CreateUser {
    #[schemars(length(min = 2, max = 40))]
    pub name: String,
    #[schemars(email)]
    pub email: Option<String>,
    pub address: Address,
}

#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ListUsers {
    /// Not more than this many.
    #[serde(default = "default_limit")]
    pub limit: usize,
    pub role: Option<Role>,
    /// Can be repeated.
    #[serde(default)]
    pub id: Vec<u32>,
}

fn default_limit() -> usize {
    20
}

#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct UserPath {
    pub id: u32,
}

fn user(id: u32) -> User {
    User {
        id,
        display_name: format!("User {id}"),
        email: None,
        roles: vec![Role::Member],
        address: Address {
            city: "Seoul".into(),
            zip: None,
        },
    }
}

macro_rules! step {
    ($name:ident: $input:ty => $output:ty, |$value:pat_param, $bus:pat_param| $body:expr) => {
        #[derive(Clone)]
        struct $name;

        #[async_trait::async_trait]
        impl Transition<$input, $output> for $name {
            type Error = String;
            type Resources = ();
            async fn run(
                &self,
                $value: $input,
                _: &(),
                $bus: &mut Bus,
            ) -> Outcome<$output, String> {
                $body
            }
        }
    };
}

step!(FindUsers: () => Page<User>, |_, bus| {
    let Some(Query(list)) = bus.read::<Query<ListUsers>>() else {
        return Outcome::fault("the route declares its query".into());
    };
    let mut items: Vec<User> = (1..=3).map(user).collect();
    items.retain(|user| list.id.is_empty() || list.id.contains(&user.id));
    items.retain(|user| list.role.as_ref().is_none_or(|role| user.roles.contains(role)));
    let total = items.len() as u32;
    items.truncate(list.limit);
    Outcome::next(Page { items, total })
});
step!(FindUser: () => User, |_, bus| match bus.read::<Path<UserPath>>() {
    Some(Path(path)) => Outcome::next(user(path.id)),
    None => Outcome::fault("the route declares its path".into()),
});
step!(Create: CreateUser => User, |new, _| Outcome::next(User {
    display_name: new.name,
    email: new.email,
    address: new.address,
    ..user(4)
}));
step!(Replace: User => User, |user, _| Outcome::next(user));
step!(FindEvents: () => Vec<Event>, |_, _| Outcome::next(vec![
    Event::Created { by: "setup".into() },
    Event::RoleChanged { from: Role::Member, to: Role::Admin },
]));
step!(FindDepartments: () => Department, |_, _| Outcome::next(Department {
    name: "All".into(),
    children: vec![],
}));

pub fn api() -> HttpIngress<()> {
    let auth = AuthGuard::<()>::bearer(vec!["example-token".into()]);
    Ranvier::http::<()>()
        .health_endpoint("/healthz")
        .group("/api", |g| {
            g.guard(auth)
                .get_json_out(
                    RouteSpec::new("/users")
                        .query::<ListUsers>()
                        .id("listUsers")
                        .summary("List users")
                        .tag("users"),
                    Axon::simple::<String>("list-users").then(FindUsers),
                )
                .post_typed_json_out(
                    RouteSpec::new("/users").tag("users"),
                    Axon::typed::<CreateUser, String>("create-user").then(Create),
                )
                .get_json_out(
                    RouteSpec::new("/users/:id")
                        .path_params::<UserPath>()
                        .tag("users"),
                    Axon::simple::<String>("find-user").then(FindUser),
                )
                .put_typed_json_out(
                    RouteSpec::new("/users/:id")
                        .path_params::<UserPath>()
                        .tag("users"),
                    Axon::typed::<User, String>("replace-user").then(Replace),
                )
                .get_json_out(
                    RouteSpec::new("/users/:id/events")
                        .path_params::<UserPath>()
                        .tag("users"),
                    Axon::simple::<String>("find-events").then(FindEvents),
                )
                .get_json_out(
                    "/departments",
                    Axon::simple::<String>("find-departments").then(FindDepartments),
                )
        })
}

pub fn document() -> Result<OpenApiDocument, OpenApiError> {
    OpenApiGenerator::from_ingress(&api())
        .title("Users API")
        .version("1.0.0")
        .with_bearer_auth()
        .with_framework_errors()
        .build()
}

#[allow(dead_code)]
fn main() -> Result<(), OpenApiError> {
    print!("{}", document()?.to_json());
    Ok(())
}
