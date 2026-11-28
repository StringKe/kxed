// golden 样例：`Option<T>` 的两种形态、`$ref`、内部标签 enum、字符串 enum、泛型实例、靠 `#[schema(as)]` 区分的同名类型、int64 字段与流。各生成器的测试用 `include!` 引入，所以这里不写内部文档注释。

use kxed_core::{AppCtx, AppErr, Collection};
use kxed_runtime::procedure::{mutation, query, subscription, Id, ListInput, Streamed, WithId};
use serde::{Deserialize, Serialize};

pub mod orders {
    /// 订单。
    #[derive(Debug, Clone, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
    #[schema(as = orders::Order)]
    pub struct Order {
        /// 订单号。
        pub id: u64,
        pub sku: String,
        pub status: super::Status,
        pub note: Option<super::Note>,
        pub title: Option<String>,
    }
}

pub mod billing {
    #[derive(Debug, Clone, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
    #[schema(as = billing::Order)]
    pub struct Order {
        pub invoice: String,
        pub amount: i32,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Note {
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Status {
    Pending,
    Shipped { carrier: String },
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct CreateOrder {
    #[garde(length(chars, min = 1, max = 32))]
    pub sku: String,
    #[garde(range(min = 1, max = 99))]
    pub qty: u32,
    #[garde(skip)]
    pub priority: Option<Priority>,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Retitle {
    #[garde(length(chars, min = 1, max = 64))]
    pub title: String,
    #[garde(skip)]
    pub priority: Option<Priority>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Normal,
    Rush,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Feed {
    #[garde(skip)]
    pub shop_id: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Change {
    pub order: orders::Order,
}

fn sample() -> orders::Order {
    orders::Order {
        id: 1,
        sku: "A-1".to_owned(),
        status: Status::Pending,
        note: None,
        title: None,
    }
}

/// 创建订单。
#[mutation(name = "orders.create")]
async fn create(_ctx: &AppCtx, _input: CreateOrder) -> Result<orders::Order, AppErr> {
    Ok(sample())
}

#[mutation(name = "create_order")]
async fn create_order(_ctx: &AppCtx, _input: CreateOrder) -> Result<billing::Order, AppErr> {
    Ok(billing::Order {
        invoice: "I-1".to_owned(),
        amount: 1,
    })
}

/// 按订单号取订单。
#[query(name = "orders.get")]
async fn get(_ctx: &AppCtx, _input: Id<u64>) -> Result<orders::Order, AppErr> {
    Ok(sample())
}

/// 改订单标题，订单号与表单字段在同一个对象里。
#[mutation(name = "orders.retitle")]
async fn retitle(_ctx: &AppCtx, _input: WithId<u64, Retitle>) -> Result<(), AppErr> {
    Ok(())
}

/// 按搜索词、筛选与排序列订单。
#[query(name = "orders.search")]
async fn search(_ctx: &AppCtx, _input: ListInput) -> Result<Collection<orders::Order>, AppErr> {
    Err(AppErr::not_found())
}

#[query(name = "orders.list")]
async fn list(_ctx: &AppCtx) -> Result<Collection<orders::Order>, AppErr> {
    Err(AppErr::not_found())
}

#[subscription(name = "orders.feed")]
async fn feed(_ctx: &AppCtx, _input: Feed) -> Result<Streamed<Change>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter([Ok(Change {
        order: sample(),
    })])))
}

#[mutation(name = "internal_sweep", internal)]
async fn internal_sweep(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(0)
}
