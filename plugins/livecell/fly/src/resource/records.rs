use super::access::authorize;
use super::{ResourceContract, ResourceOperation};
use kxed_livecell_sdui::table::{
    DetailFuture, RecordError, RecordFuture, RecordSource, TableQuery,
};
use kxed_livecell_sdui::Viewer;
use std::sync::Arc;

/// 列表页的数据源外壳：每次取一页、取子行与取展开数据之前都重新检查列表权限，
/// 页面挂着的这段时间里权限被撤销，下一次展开就拿不到数据。
pub(super) struct ScopedRecords<R> {
    resource: Arc<R>,
    viewer: Viewer,
}

impl<R: ResourceContract> ScopedRecords<R> {
    pub(super) fn source(resource: Arc<R>, viewer: Viewer) -> Arc<dyn RecordSource> {
        Arc::new(Self { resource, viewer })
    }

    async fn authorize(&self) -> Result<(), RecordError> {
        authorize(
            self.resource.as_ref(),
            &self.viewer,
            None,
            ResourceOperation::List,
        )
        .await?;
        Ok(())
    }
}

impl<R: ResourceContract> RecordSource for ScopedRecords<R> {
    fn load<'a>(&'a self, query: &'a TableQuery) -> RecordFuture<'a> {
        Box::pin(async move {
            self.authorize().await?;
            self.resource.records(&self.viewer).load(query).await
        })
    }

    fn children<'a>(&'a self, query: &'a TableQuery, parent: &'a str) -> RecordFuture<'a> {
        Box::pin(async move {
            self.authorize().await?;
            self.resource
                .records(&self.viewer)
                .children(query, parent)
                .await
        })
    }

    fn detail<'a>(&'a self, query: &'a TableQuery, key: &'a str) -> DetailFuture<'a> {
        Box::pin(async move {
            self.authorize().await?;
            self.resource.records(&self.viewer).detail(query, key).await
        })
    }
}
