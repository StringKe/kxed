use crate::{IndexSchema, IndexWriter, SearchError};
use futures_util::future::BoxFuture;
use std::sync::{Mutex, MutexGuard, PoisonError};

type Ensure<E> = for<'a> fn(&'a E, &'a IndexSchema) -> BoxFuture<'a, Result<(), SearchError>>;

/// 启动时引擎不可达、没建成的索引。首次读写前先补 `ensure_index`，
/// 否则写入因索引缺失返回 `InvalidRequest`，且此后没有任何调用方补建。
pub(crate) struct Unprepared<E> {
    schemas: Mutex<Vec<IndexSchema>>,
    ensure: Ensure<E>,
}

fn ensure<'a, E: IndexWriter>(
    engine: &'a E,
    schema: &'a IndexSchema,
) -> BoxFuture<'a, Result<(), SearchError>> {
    Box::pin(engine.ensure_index(schema))
}

impl<E: IndexWriter> Unprepared<E> {
    pub(crate) fn new(schemas: Vec<IndexSchema>) -> Self {
        Self {
            schemas: Mutex::new(schemas),
            ensure: ensure::<E>,
        }
    }
}

impl<E> Unprepared<E> {
    /// 补建仍失败时原样返回错误，调用方这次不读写；并发的首次调用各自 ensure 一次，`ensure_index` 幂等。
    pub(crate) async fn prepare(&self, engine: &E, index: &str) -> Result<(), SearchError> {
        let schema = self
            .lock()
            .iter()
            .find(|schema| schema.index() == index)
            .cloned();
        let Some(schema) = schema else {
            return Ok(());
        };
        (self.ensure)(engine, &schema).await?;
        self.forget(index);
        Ok(())
    }

    pub(crate) fn forget(&self, index: &str) {
        self.lock().retain(|schema| schema.index() != index);
    }

    fn lock(&self) -> MutexGuard<'_, Vec<IndexSchema>> {
        self.schemas.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
