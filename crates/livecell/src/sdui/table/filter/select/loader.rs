//! 下拉筛选器的取数来源：一次取全量，或按输入词向服务端要匹配项。

use super::FilterOption;
use crate::fly::ResourceError;
use crate::sdui::Viewer;
use crate::sdui::fields::remote_options::RemoteOptionsLoader;
use crate::sdui::table::TableQuery;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

type FilterOptionsFuture =
    Pin<Box<dyn Future<Output = Result<Vec<FilterOption>, ResourceError>> + Send>>;

type FilterOptionsFn = Arc<dyn Fn(&Viewer, &TableQuery) -> FilterOptionsFuture + Send + Sync>;

#[derive(Clone)]
pub(crate) enum FilterOptionsSource {
    All(FilterOptionsFn),
    Remote(RemoteOptionsLoader),
}

#[doc(hidden)]
#[derive(Clone)]
pub struct AsyncFilterOptionsLoader {
    pub(crate) source: FilterOptionsSource,
    depends_on_query: bool,
}

impl AsyncFilterOptionsLoader {
    pub(crate) fn viewer_only<F, Fut>(loader: F) -> Self
    where
        F: Fn(&Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Vec<FilterOption>, ResourceError>> + Send + 'static,
    {
        Self {
            source: FilterOptionsSource::All(Arc::new(move |viewer, _query| {
                Box::pin(loader(viewer))
            })),
            depends_on_query: false,
        }
    }

    pub(crate) fn with_query<F, Fut>(loader: F) -> Self
    where
        F: Fn(&Viewer, &TableQuery) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Vec<FilterOption>, ResourceError>> + Send + 'static,
    {
        Self {
            source: FilterOptionsSource::All(Arc::new(move |viewer, query| {
                Box::pin(loader(viewer, query))
            })),
            depends_on_query: true,
        }
    }

    pub(crate) fn remote(loader: RemoteOptionsLoader) -> Self {
        Self {
            source: FilterOptionsSource::Remote(loader),
            depends_on_query: true,
        }
    }

    pub(crate) fn depends_on_query(&self) -> bool {
        self.depends_on_query
    }

    pub(crate) fn is_remote(&self) -> bool {
        matches!(self.source, FilterOptionsSource::Remote(_))
    }
}
