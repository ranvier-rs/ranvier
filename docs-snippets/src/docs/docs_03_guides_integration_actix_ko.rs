// Generated from docs/03_guides/integration_actix_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/integration_actix_ko.md block 01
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

// Ranvier transition 정의
#[transition]
async fn process_order(
    order: Order,
    _res: &(),
    bus: &mut Bus
) -> Outcome<OrderResult, AppError> {
    // 비즈니스 로직
    Outcome::Next(OrderResult { id: order.id, status: "processed".into() })
}

// actix 핸들러
async fn create_order(
    req: HttpRequest,
    order: web::Json<Order>,
    pipeline: web::Data<Axon<Order, OrderResult, AppError, ()>>
) -> HttpResponse {
    let mut bus = Bus::new();

    // 선택사항: 요청에서 인증 정보를 추출하여 Bus에 저장
    if let Some(auth) = req.extensions().get::<AuthContext>() {
        bus.insert(auth.clone());
    }

    // Ranvier 파이프라인 실행
    // 영속 저장소를 설정하지 않았으므로 report는 Unpersisted입니다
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

// actix 앱 설정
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
