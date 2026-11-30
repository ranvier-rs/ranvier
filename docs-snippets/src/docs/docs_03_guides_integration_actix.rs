// Generated from docs/03_guides/integration_actix.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/integration_actix.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use serde::{Deserialize, Serialize};
#[derive(Serialize, Deserialize)]
struct Order { id: u64 }
#[derive(Serialize, Deserialize)]
struct OrderResult { id: u64, status: String }
#[derive(Debug, Serialize, Deserialize)]
enum AppError {}
use actix_web::{web, App, HttpMessage, HttpRequest, HttpResponse, HttpServer};
use ranvier_core::{iam::AuthContext, Bus, Outcome};
use ranvier_macros::transition;
use ranvier_runtime::{Axon, ExecutionReport};

// Define your Ranvier transition
#[transition]
async fn process_order(
    order: Order,
    _res: &(),
    bus: &mut Bus
) -> Outcome<OrderResult, AppError> {
    // Your business logic here
    Outcome::Next(OrderResult { id: order.id, status: "processed".into() })
}

// actix handler
async fn create_order(
    req: HttpRequest,
    order: web::Json<Order>,
    pipeline: web::Data<Axon<Order, OrderResult, AppError, ()>>
) -> HttpResponse {
    let mut bus = Bus::new();

    // Optional: Extract auth from request and put in Bus
    if let Some(auth) = req.extensions().get::<AuthContext>() {
        bus.insert(auth.clone());
    }

    // Execute Ranvier pipeline
    // No persistence store is configured, so the report is Unpersisted
    match pipeline.execute(order.into_inner(), &(), &mut bus).await {
        ExecutionReport::Unpersisted { result: Outcome::Next(result), .. } => {
            HttpResponse::Ok().json(result)
        }
        ExecutionReport::Unpersisted { result: Outcome::Fault(err), .. } => {
            HttpResponse::BadRequest().json(err)
        }
        _ => HttpResponse::InternalServerError().finish(),
    }
}

// actix app setup
#[actix_web::main]
async fn main() -> std::io::Result<()> {
    let pipeline = Axon::typed::<Order, AppError>("order-pipeline")
        .then(process_order);

    HttpServer::new(move || {
        App::new()
            .app_data(web::Data::new(pipeline.clone()))
            .route("/orders", web::post().to(create_order))
    })
    .bind(("127.0.0.1", 8080))?
    .run()
    .await
}
}
