//! 表格数据源：一次 load 返回一页记录。实现方写 `async fn`，表格与列表持有装箱后的 `SharedRecordSource`；
//! load 的借用活到 future 结束，实现里可以直接 await 外部查询。

mod cursors;
mod error;
mod group;
mod memory;
mod page;
mod procedure;
pub(crate) mod tree;

pub(crate) use cursors::CursorToken;
pub use cursors::PageCursors;
#[cfg(feature = "fly")]
pub(crate) use error::LocalizedError;
pub use error::RecordError;
pub use group::RecordGroup;
pub use memory::MemoryRecords;
pub use page::{Record, RecordPage};
pub use procedure::{
    ProcedureRecords, ProcedureRecordsExt, list_input, record_failure, record_page,
};
pub use tree::tree_records;

use super::query::TableQuery;
use crate::sdui::ComponentFuture;
use serde_json::Value;
use std::future::Future;
use std::sync::Arc;

/// 表格取数的入口。核心语义是「按查询取一页记录」，没有查询构造器、关系与迁移概念，SQL、HTTP、缓存与内存集合都能实现它。
/// 树形子行与展开行数据是两个可选入口，只在表格展开对应行时于 mount 或 event 中调用，render 仍然只读已经取回的数据。
pub trait RecordSource: Send + Sync + 'static {
    fn load(
        &self,
        query: &TableQuery,
    ) -> impl Future<Output = Result<RecordPage, RecordError>> + Send;

    /// 一个树节点的直接子行。`parent` 是已经在表格里的节点 key，实现必须照常按可信 viewer 应用租户与行级条件，不能因为父行可见就放行它的子行。
    fn children(
        &self,
        _query: &TableQuery,
        _parent: &str,
    ) -> impl Future<Output = Result<RecordPage, RecordError>> + Send {
        async {
            Err(RecordError::translated(
                crate::sdui::i18n::builtin().message("sdui-record-error-children"),
            ))
        }
    }

    /// 展开行里要展示的数据，结果交给 `Table::expandable` 的渲染闭包。默认没有额外数据。
    fn detail(
        &self,
        _query: &TableQuery,
        _key: &str,
    ) -> impl Future<Output = Result<Value, RecordError>> + Send {
        async { Ok(Value::Null) }
    }
}

/// 同一个数据源要同时交给表格与列表时传它的 `Arc`。
impl<S: RecordSource> RecordSource for Arc<S> {
    fn load(
        &self,
        query: &TableQuery,
    ) -> impl Future<Output = Result<RecordPage, RecordError>> + Send {
        RecordSource::load(&**self, query)
    }

    fn children(
        &self,
        query: &TableQuery,
        parent: &str,
    ) -> impl Future<Output = Result<RecordPage, RecordError>> + Send {
        RecordSource::children(&**self, query, parent)
    }

    fn detail(
        &self,
        query: &TableQuery,
        key: &str,
    ) -> impl Future<Output = Result<Value, RecordError>> + Send {
        RecordSource::detail(&**self, query, key)
    }
}

/// 返回 `impl Future` 的 trait 不能做成 trait object，`SharedRecordSource` 经这一层装箱。
trait ErasedRecordSource: Send + Sync + 'static {
    fn load<'a>(
        &'a self,
        query: &'a TableQuery,
    ) -> ComponentFuture<'a, Result<RecordPage, RecordError>>;

    fn children<'a>(
        &'a self,
        query: &'a TableQuery,
        parent: &'a str,
    ) -> ComponentFuture<'a, Result<RecordPage, RecordError>>;

    fn detail<'a>(
        &'a self,
        query: &'a TableQuery,
        key: &'a str,
    ) -> ComponentFuture<'a, Result<Value, RecordError>>;
}

impl<S: RecordSource> ErasedRecordSource for S {
    fn load<'a>(
        &'a self,
        query: &'a TableQuery,
    ) -> ComponentFuture<'a, Result<RecordPage, RecordError>> {
        Box::pin(RecordSource::load(self, query))
    }

    fn children<'a>(
        &'a self,
        query: &'a TableQuery,
        parent: &'a str,
    ) -> ComponentFuture<'a, Result<RecordPage, RecordError>> {
        Box::pin(RecordSource::children(self, query, parent))
    }

    fn detail<'a>(
        &'a self,
        query: &'a TableQuery,
        key: &'a str,
    ) -> ComponentFuture<'a, Result<Value, RecordError>> {
        Box::pin(RecordSource::detail(self, query, key))
    }
}

/// 可共享的数据源，`TableState`、`ListState` 与 `ResourceContract::records` 持有它。
/// 用 `SharedRecordSource::new(source)` 包任何 `RecordSource`，已有异步查询函数时用 `record_loader`。
#[derive(Clone)]
pub struct SharedRecordSource(Arc<dyn ErasedRecordSource>);

impl SharedRecordSource {
    pub fn new(source: impl RecordSource) -> Self {
        Self(Arc::new(source))
    }

    pub async fn load(&self, query: &TableQuery) -> Result<RecordPage, RecordError> {
        ErasedRecordSource::load(&*self.0, query).await
    }

    pub async fn children(
        &self,
        query: &TableQuery,
        parent: &str,
    ) -> Result<RecordPage, RecordError> {
        ErasedRecordSource::children(&*self.0, query, parent).await
    }

    pub async fn detail(&self, query: &TableQuery, key: &str) -> Result<Value, RecordError> {
        ErasedRecordSource::detail(&*self.0, query, key).await
    }
}

/// `TableState::new("users", MemoryRecords::new(rows))` 这类接收处直接传数据源，不必先包一层。
impl<S: RecordSource> From<S> for SharedRecordSource {
    fn from(source: S) -> Self {
        Self::new(source)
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
    fn load(
        &self,
        query: &TableQuery,
    ) -> impl Future<Output = Result<RecordPage, RecordError>> + Send {
        (self.load)(query.clone())
    }
}

/// 把异步取数闭包包成可共享的数据源，直接交给 `TableState::new`。
pub fn record_loader<F, Fut>(load: F) -> SharedRecordSource
where
    F: Fn(TableQuery) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<RecordPage, RecordError>> + Send + 'static,
{
    SharedRecordSource::new(RecordLoader::new(load))
}
