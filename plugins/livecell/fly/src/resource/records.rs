use super::access::authorize;
use super::{ResourceContract, ResourceOperation};
use kxed_livecell_sdui::table::{
    RecordError, RecordPage, RecordSource, SharedRecordSource, TableQuery,
};
use kxed_livecell_sdui::Viewer;
use serde_json::Value;
use std::sync::Arc;

/// 列表页的数据源外壳：每次取一页、取子行与取展开数据之前都重新检查列表权限，
/// 页面挂着的这段时间里权限被撤销，下一次展开就拿不到数据。回收站另要 `Restore`，取数改走 `list_deleted`。
pub(super) struct ScopedRecords<R> {
    resource: Arc<R>,
    viewer: Viewer,
    deleted: bool,
}

impl<R: ResourceContract> ScopedRecords<R> {
    pub(super) fn source(resource: Arc<R>, viewer: Viewer, deleted: bool) -> SharedRecordSource {
        SharedRecordSource::new(Self {
            resource,
            viewer,
            deleted,
        })
    }

    async fn authorize(&self) -> Result<(), RecordError> {
        let access = authorize(
            self.resource.as_ref(),
            &self.viewer,
            None,
            ResourceOperation::List,
        )
        .await?;
        if self.deleted {
            access.require(ResourceOperation::Restore)?;
        }
        Ok(())
    }
}

impl<R: ResourceContract> RecordSource for ScopedRecords<R> {
    async fn load(&self, query: &TableQuery) -> Result<RecordPage, RecordError> {
        self.authorize().await?;
        if self.deleted {
            return Ok(self.resource.list_deleted(&self.viewer, query).await?);
        }
        Ok(self.resource.list(&self.viewer, query).await?)
    }

    async fn children(&self, query: &TableQuery, parent: &str) -> Result<RecordPage, RecordError> {
        self.authorize().await?;
        self.resource
            .records(&self.viewer)
            .children(query, parent)
            .await
    }

    async fn detail(&self, query: &TableQuery, key: &str) -> Result<Value, RecordError> {
        self.authorize().await?;
        self.resource.records(&self.viewer).detail(query, key).await
    }
}
