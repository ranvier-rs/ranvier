// Generated from docs/04_tutorials/tutorial_todo_api.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/04_tutorials/tutorial_todo_api.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Todo {
    pub id: u64,
    pub title: String,
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateTodo {
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateTodo {
    pub title: Option<String>,
    pub done: Option<bool>,
}

/// Shared in-memory store — passed as Ranvier Resources
#[derive(Clone)]
pub struct TodoStore {
    pub todos: Arc<Mutex<HashMap<u64, Todo>>>,
    pub next_id: Arc<Mutex<u64>>,
}

impl TodoStore {
    pub fn new() -> Self {
        Self {
            todos: Arc::new(Mutex::new(HashMap::new())),
            next_id: Arc::new(Mutex::new(1)),
        }
    }
}
}

// docs/04_tutorials/tutorial_todo_api.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
mod model {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    #[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
    pub struct Todo { pub id: u64, pub title: String, pub done: bool }
    #[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
    pub struct CreateTodo { pub title: String }
    #[derive(Clone)]
    pub struct TodoStore { pub todos: Arc<Mutex<HashMap<u64, Todo>>>, pub next_id: Arc<Mutex<u64>> }
    impl TodoStore { pub fn new() -> Self { todo!() } }
}
mod handlers {
use super::model::{CreateTodo, Todo, TodoStore};
use ranvier_core::prelude::*;

#[derive(Clone)]
pub struct ListTodos;

#[async_trait::async_trait]
impl Transition<(), String> for ListTodos {
    type Error = String;
    type Resources = TodoStore;

    async fn run(&self, _: (), store: &TodoStore, _: &mut Bus) -> Outcome<String, String> {
        let todos = store.todos.lock().unwrap();
        let list: Vec<&Todo> = todos.values().collect();
        match serde_json::to_string(&list) {
            Ok(json) => Outcome::Next(json),
            Err(e) => Outcome::Fault(e.to_string()),
        }
    }
}

#[derive(Clone)]
pub struct CreateTodoHandler;

#[async_trait::async_trait]
impl Transition<CreateTodo, String> for CreateTodoHandler {
    type Error = String;
    type Resources = TodoStore;

    async fn run(&self, body: CreateTodo, store: &TodoStore, _: &mut Bus) -> Outcome<String, String> {
        // `post_json` deserializes the request body into the Axon input
        let mut next_id = store.next_id.lock().unwrap();
        let id = *next_id;
        *next_id += 1;

        let todo = Todo { id, title: body.title, done: false };
        store.todos.lock().unwrap().insert(id, todo.clone());

        match serde_json::to_string(&todo) {
            Ok(json) => Outcome::Next(json),
            Err(e) => Outcome::Fault(e.to_string()),
        }
    }
}
}
}

// docs/04_tutorials/tutorial_todo_api.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
mod model {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    #[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
    pub struct Todo { pub id: u64, pub title: String, pub done: bool }
    #[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
    pub struct CreateTodo { pub title: String }
    #[derive(Clone)]
    pub struct TodoStore { pub todos: Arc<Mutex<HashMap<u64, Todo>>>, pub next_id: Arc<Mutex<u64>> }
    impl TodoStore { pub fn new() -> Self { todo!() } }
}
mod handlers {
    use ranvier_core::prelude::*;
    #[derive(Clone)]
    pub struct ListTodos;
    #[async_trait::async_trait]
    impl Transition<(), String> for ListTodos {
        type Error = String;
        type Resources = super::model::TodoStore;
        async fn run(&self, _: (), _: &super::model::TodoStore, _: &mut Bus) -> Outcome<String, String> { todo!() }
    }
    #[derive(Clone)]
    pub struct CreateTodoHandler;
    #[async_trait::async_trait]
    impl Transition<super::model::CreateTodo, String> for CreateTodoHandler {
        type Error = String;
        type Resources = super::model::TodoStore;
        async fn run(&self, _: super::model::CreateTodo, _: &super::model::TodoStore, _: &mut Bus) -> Outcome<String, String> { todo!() }
    }
}
use handlers::{CreateTodoHandler, ListTodos};
use model::{CreateTodo, TodoStore};
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
use ranvier_runtime::Axon;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();

    let store = TodoStore::new();

    let list_todos = Axon::<(), (), String, TodoStore>::new("list-todos")
        .then(ListTodos);
    let create_todo = Axon::<CreateTodo, CreateTodo, String, TodoStore>::new("create-todo")
        .then(CreateTodoHandler);

    println!("TODO API running on http://127.0.0.1:3000");

    Ranvier::http::<TodoStore>()
        .bind("127.0.0.1:3000")
        .get("/todos", list_todos)
        .post_json("/todos", create_todo)
        .run(store)
        .await
        .map_err(|e| anyhow::anyhow!("{}", e))?;

    Ok(())
}
}
