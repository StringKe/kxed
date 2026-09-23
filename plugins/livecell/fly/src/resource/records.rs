use super::access::authorize;
use super::{ResourceContract, ResourceOperation};
use kxed_livecell_sdui::table::{RecordFuture, RecordSource, TableQuery};
use kxed_livecell_sdui::Viewer;
use std::sync::Arc;

pub(super) struct ScopedRecords<R> {
    resource: Arc<R>,
    viewer: Viewer,
}

impl<R: ResourceContract> ScopedRecords<R> {
    pub(super) fn source(resource: Arc<R>, viewer: Viewer) -> Arc<dyn RecordSource> {
        Arc::new(Self { resource, viewer })
    }
}

impl<R: ResourceContract> RecordSource for ScopedRecords<R> {
    fn load<'a>(&'a self, query: &'a TableQuery) -> RecordFuture<'a> {
        Box::pin(async move {
            authorize(
                self.resource.as_ref(),
                &self.viewer,
                None,
                ResourceOperation::List,
            )
            .await?;
            self.resource.records(&self.viewer).load(query).await
        })
    }
}
