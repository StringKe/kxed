use crate::{IndexSchema, IndexWriter, SearchError};
use futures_util::future::BoxFuture;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

type Ensure<E> = for<'a> fn(&'a E, &'a IndexSchema) -> BoxFuture<'a, Result<(), SearchError>>;

/// 启动时引擎不可达、没建成的索引。首次读写前先补 `ensure_index`，
/// 否则写入因索引缺失返回 `InvalidRequest`，且此后没有任何调用方补建。
pub(crate) struct Unprepared<E> {
    pending: Mutex<Vec<Pending>>,
    settled: AtomicBool,
    ensure: Ensure<E>,
}

struct Pending {
    schema: IndexSchema,
    flight: Arc<Flight>,
}

/// 同一索引同一时刻只有一次 `ensure_index` 在途，排队的调用共享它的结局。
#[derive(Default)]
struct Flight {
    failures: AtomicU64,
    turn: tokio::sync::Mutex<Option<SearchError>>,
}

fn ensure<'a, E: IndexWriter>(
    engine: &'a E,
    schema: &'a IndexSchema,
) -> BoxFuture<'a, Result<(), SearchError>> {
    Box::pin(engine.ensure_index(schema))
}

impl<E: IndexWriter> Unprepared<E> {
    pub(crate) fn new(schemas: Vec<IndexSchema>) -> Self {
        let pending = schemas
            .into_iter()
            .map(|schema| Pending {
                schema,
                flight: Arc::default(),
            })
            .collect();
        Self {
            pending: Mutex::new(pending),
            settled: AtomicBool::new(false),
            ensure: ensure::<E>,
        }
    }
}

impl<E> Unprepared<E> {
    /// 补建失败时原样返回错误，调用方这次不读写；排队期间在途那次失败的调用拿到同一个错误，不再各自重试。
    pub(crate) async fn prepare(&self, engine: &E, index: &str) -> Result<(), SearchError> {
        if self.settled.load(Ordering::Acquire) {
            return Ok(());
        }
        let Some((schema, flight)) = self.find(index) else {
            return Ok(());
        };
        let seen = flight.failures.load(Ordering::Acquire);
        let mut last = flight.turn.lock().await;
        if self.find(index).is_none() {
            return Ok(());
        }
        if flight.failures.load(Ordering::Acquire) != seen {
            return Err(last.clone().unwrap_or(SearchError::Unavailable));
        }
        match (self.ensure)(engine, &schema).await {
            Ok(()) => {
                self.forget(index);
                Ok(())
            }
            Err(error) => {
                *last = Some(error.clone());
                flight.failures.fetch_add(1, Ordering::Release);
                Err(error)
            }
        }
    }

    pub(crate) fn forget(&self, index: &str) {
        let mut pending = self.lock();
        pending.retain(|entry| entry.schema.index() != index);
        if pending.is_empty() {
            self.settled.store(true, Ordering::Release);
        }
    }

    fn find(&self, index: &str) -> Option<(IndexSchema, Arc<Flight>)> {
        self.lock()
            .iter()
            .find(|entry| entry.schema.index() == index)
            .map(|entry| (entry.schema.clone(), entry.flight.clone()))
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Pending>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
