//! 四个对外 procedure：只读查询、创建写入、带业务错误码的取消与流式订阅。每个函数同时暴露标准 REST 路由与 `/_rpc`，`OpenApiPlugin` 自动把两套路径投影进 `/openapi.json` 与 `/asyncapi.json`。
//! `clients/` 下的样例用生成的客户端调用它们。

use kxed::plugins::openapi::utoipa::openapi::{
    self,
    security::{HttpAuthScheme, HttpBuilder, SecurityScheme},
};
use kxed::plugins::openapi::OpenApiPlugin;
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct LookupOrder {
    #[garde(range(min = 1))]
    pub id: u64,
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct CreateOrder {
    #[garde(length(chars, min = 1, max = 32))]
    pub sku: String,
    #[garde(range(min = 1, max = 99))]
    pub qty: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Order {
    pub id: u64,
    pub sku: String,
    pub qty: u32,
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct Watch {
    #[garde(range(min = 1, max = 10))]
    pub count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Tick {
    pub n: u32,
}

/// 按订单号读取详情：同时暴露 `GET /orders/{id}` 与 `POST /_rpc/orders.get`。
#[query(name = "orders.get", public, get = "/orders/{id}")]
async fn get_order(_ctx: &AppCtx, input: LookupOrder) -> Result<Order, AppErr> {
    Ok(Order {
        id: input.id,
        sku: "A-1".to_owned(),
        qty: 2,
    })
}

/// 下单：REST 路由返回 201；sku 为空或数量越界时返回 422，`fields` 指出字段。
#[mutation(name = "orders.create", public, post = "/orders", status = 201)]
async fn create(_ctx: &AppCtx, input: CreateOrder) -> Result<Order, AppErr> {
    Ok(Order {
        id: 7,
        sku: input.sku,
        qty: input.qty,
    })
}

/// 已发货的订单不能取消：409 `order_shipped`。
#[mutation(name = "orders.cancel", public, post = "/orders/cancel")]
async fn cancel(_ctx: &AppCtx, _input: Watch) -> Result<(), AppErr> {
    Err(AppErr::new(StatusCode::CONFLICT, "the order has shipped").with_code("order_shipped"))
}

/// 推送 `count` 个递增的 tick 后结束：同时支持 `GET /orders/ticks?count=3` SSE、`POST /_rpc/orders.ticks` 与 `/_rpc/ws`。
#[subscription(name = "orders.ticks", public, get = "/orders/ticks")]
async fn ticks(_ctx: &AppCtx, input: Watch) -> Result<Streamed<Tick>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter(
        (1..=input.count).map(|n| Ok(Tick { n })),
    )))
}

/// 非 `public` 的 procedure（内置的 `session.current`、`upload.begin`）在 `/openapi.json` 里引用这个方案。
fn bearer() -> openapi::OpenApi {
    let scheme = SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build());
    let components = openapi::ComponentsBuilder::new()
        .security_scheme("bearer", scheme)
        .build();
    openapi::OpenApiBuilder::new()
        .components(Some(components))
        .build()
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(OpenApiPlugin::new().with_document(bearer()))
        .run()
        .await
}
