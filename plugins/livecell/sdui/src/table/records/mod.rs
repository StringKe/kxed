//! 表格数据源：一次 load 返回一页记录。trait 保持 dyn 安全，表格因此能持有
//! `Arc<dyn RecordSource>`；load 的借用活到 future 结束，实现里可以直接 await 外部查询。

mod cursors;
mod group;
mod memory;
mod page;
pub(crate) mod tree;

pub use cursors::PageCursors;
pub use group::RecordGroup;
pub use memory::MemoryRecords;
pub use page::{Record, RecordError, RecordPage};
pub use tree::tree_records;

use super::query::TableQuery;
use crate::ComponentFuture;
use serde_json::Value;
use std::future::Future;
use std::sync::Arc;

/// 数据源返回的 future。借用 self 与 query 都活到 await 结束，
/// 实现不必先把查询条件复制一份再取数。
pub type RecordFuture<'a> = ComponentFuture<'a, Result<RecordPage, RecordError>>;

/// 展开行预取数据的 future。
pub type DetailFuture<'a> = ComponentFuture<'a, Result<Value, RecordError>>;

/// 表格取数的入口。核心语义是「按查询取一页记录」，没有查询构造器、关系与迁移概念，
/// SQL、HTTP、缓存与内存集合都能实现它。树形子行与展开行数据是两个可选入口，
/// 只在表格展开对应行时于 mount 或 event 中调用，render 仍然只读已经取回的数据。
pub trait RecordSource: Send + Sync + 'static {
    fn load<'a>(&'a self, query: &'a TableQuery) -> RecordFuture<'a>;

    /// 一个树节点的直接子行。`parent` 是已经在表格里的节点 key，实现必须照常按可信 viewer
    /// 应用租户与行级条件，不能因为父行可见就放行它的子行。
    fn children<'a>(&'a self, _query: &'a TableQuery, _parent: &'a str) -> RecordFuture<'a> {
        Box::pin(async { Err(RecordError::new("Child rows are not available")) })
    }

    /// 展开行里要展示的数据，结果交给 `Table::expandable` 的渲染闭包。默认没有额外数据。
    fn detail<'a>(&'a self, _query: &'a TableQuery, _key: &'a str) -> DetailFuture<'a> {
        Box::pin(async { Ok(Value::Null) })
    }
}

/// 闭包数据源：产品手里已有的异步查询函数可以直接接上，不必写 trait impl。
/// 闭包收到的是查询的副本，实现因此可以把它 move 进 'static future。
pub struct RecordLoader<F> {
    load: F,
}

impl<F, Fut> RecordLoader<F>
where
    F: Fn(TableQuery) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<RecordPage, RecordError>> + Send + 'static,
{
    pub fn new(load: F) -> Self {
        Self { load }
    }
}

impl<F, Fut> RecordSource for RecordLoader<F>
where
    F: Fn(TableQuery) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<RecordPage, RecordError>> + Send + 'static,
{
    fn load<'a>(&'a self, query: &'a TableQuery) -> RecordFuture<'a> {
        Box::pin((self.load)(query.clone()))
    }
}

/// 把异步取数闭包包成可共享的数据源，直接交给 `TableState::new`。
pub fn record_loader<F, Fut>(load: F) -> Arc<dyn RecordSource>
where
    F: Fn(TableQuery) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<RecordPage, RecordError>> + Send + 'static,
{
    Arc::new(RecordLoader::new(load))
}
