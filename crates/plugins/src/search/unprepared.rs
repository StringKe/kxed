use crate::search::{IndexSchema, IndexWriter, SearchError};
use futures_util::future::BoxFuture;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

type Ensure<E> = for<'a> fn(&'a E, &'a IndexSchema) -> BoxFuture<'a, Result<(), SearchError>>;

/// 启动时引擎不可达、没建成的索引。首次读写前先补 `ensure_index`，否则写入因索引缺失返回 `InvalidRequest`。
/// 索引集合构造后不变，每个索引自带就绪标志：已建成与不在集合里的索引读写不加锁，不受其他仍在补建的索引影响。
pub(crate) struct Unprepared<E> {
    pending: HashMap<String, Pending>,
    ensure: Ensure<E>,
}

/// 同一索引同一时刻只有一次 `ensure_index` 在途，排队的调用共享它的结局。
struct Pending {
    schema: IndexSchema,
    ready: AtomicBool,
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
        Self::with_ensure(schemas, ensure::<E>)
    }
}

impl<E> Unprepared<E> {
    fn with_ensure(schemas: Vec<IndexSchema>, ensure: Ensure<E>) -> Self {
        let pending = schemas
            .into_iter()
            .map(|schema| {
                let pending = Pending {
                    ready: AtomicBool::new(false),
                    failures: AtomicU64::new(0),
                    turn: tokio::sync::Mutex::new(None),
                    schema,
                };
                (pending.schema.index().to_owned(), pending)
            })
            .collect();
        Self { pending, ensure }
    }

    /// 补建失败时直接返回错误；排队等待同一次在途补建的并发调用共享该错误结果，避免重复重试。
    pub(crate) async fn prepare(&self, engine: &E, index: &str) -> Result<(), SearchError> {
        let Some(entry) = self.pending.get(index) else {
            return Ok(());
        };
        if entry.ready.load(Ordering::Acquire) {
            return Ok(());
        }
        let seen = entry.failures.load(Ordering::Acquire);
        let mut last = entry.turn.lock().await;
        if entry.ready.load(Ordering::Acquire) {
            return Ok(());
        }
        if entry.failures.load(Ordering::Acquire) != seen {
            return Err(last.clone().unwrap_or(SearchError::Unavailable));
        }
        match (self.ensure)(engine, &entry.schema).await {
            Ok(()) => {
                entry.ready.store(true, Ordering::Release);
                Ok(())
            }
            Err(error) => {
                *last = Some(error.clone());
                entry.failures.fetch_add(1, Ordering::Release);
                Err(error)
            }
        }
    }

    pub(crate) fn forget(&self, index: &str) {
        if let Some(entry) = self.pending.get(index) {
            entry.ready.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::FutureExt;
    use kxed_core::testing::EVENT_LIMIT;
    use std::sync::Arc;
    use tokio::sync::Semaphore;

    /// 计数的 `ensure_index`：`gates` 里的索引要等放行才返回，`broken` 里的索引放行后返回 `Unavailable`。
    struct Stub {
        calls: HashMap<&'static str, AtomicU64>,
        open: Semaphore,
        gates: &'static [&'static str],
        broken: &'static [&'static str],
    }

    impl Stub {
        fn new(gates: &'static [&'static str], broken: &'static [&'static str]) -> Self {
            let calls = ["a", "b"]
                .into_iter()
                .map(|index| (index, AtomicU64::new(0)))
                .collect();
            Self {
                calls,
                open: Semaphore::new(0),
                gates,
                broken,
            }
        }

        fn calls(&self, index: &str) -> u64 {
            self.calls[index].load(Ordering::SeqCst)
        }
    }

    fn stub_ensure<'a>(
        stub: &'a Stub,
        schema: &'a IndexSchema,
    ) -> BoxFuture<'a, Result<(), SearchError>> {
        Box::pin(async move {
            let index = schema.index();
            stub.calls[index].fetch_add(1, Ordering::SeqCst);
            if stub.gates.contains(&index) {
                let permit = stub.open.acquire().await.expect("the gate is never closed");
                permit.forget();
            }
            if stub.broken.contains(&index) {
                Err(SearchError::Unavailable)
            } else {
                Ok(())
            }
        })
    }

    fn unprepared() -> Unprepared<Stub> {
        let schemas = ["a", "b"]
            .into_iter()
            .map(|index| IndexSchema::new(index, "items", "id"))
            .collect();
        Unprepared::with_ensure(schemas, stub_ensure)
    }

    #[tokio::test]
    async fn a_built_index_is_read_without_waiting_for_another_index_still_being_prepared() {
        let stub = Stub::new(&["a"], &[]);
        let unprepared = unprepared();
        let mut first = std::pin::pin!(unprepared.prepare(&stub, "a"));
        assert!(futures_util::poll!(first.as_mut()).is_pending());
        let mut queued = std::pin::pin!(unprepared.prepare(&stub, "a"));
        assert!(
            futures_util::poll!(queued.as_mut()).is_pending(),
            "a second first call queues behind the flight"
        );
        let immediate = |index: &str| unprepared.prepare(&stub, index).now_or_never();
        assert_eq!(immediate("b"), Some(Ok(())));
        assert_eq!(
            immediate("b"),
            Some(Ok(())),
            "b is built and not prepared again"
        );
        assert_eq!(immediate("unregistered"), Some(Ok(())));
        assert_eq!((stub.calls("a"), stub.calls("b")), (1, 1));
        stub.open.add_permits(1);
        assert_eq!(tokio::join!(first, queued), (Ok(()), Ok(())));
        assert_eq!(
            stub.calls("a"),
            1,
            "the queued call shares the single flight"
        );
        assert_eq!(unprepared.prepare(&stub, "a").now_or_never(), Some(Ok(())));
    }

    #[tokio::test]
    async fn queued_calls_share_a_failed_flight_and_the_next_call_retries() {
        let stub = Stub::new(&["a"], &["a"]);
        let unprepared = unprepared();
        let mut first = std::pin::pin!(unprepared.prepare(&stub, "a"));
        assert!(futures_util::poll!(first.as_mut()).is_pending());
        let mut queued = std::pin::pin!(unprepared.prepare(&stub, "a"));
        assert!(futures_util::poll!(queued.as_mut()).is_pending());
        stub.open.add_permits(1);
        let unavailable = Err(SearchError::Unavailable);
        assert_eq!(
            tokio::join!(first, queued),
            (unavailable.clone(), unavailable.clone())
        );
        assert_eq!(
            stub.calls("a"),
            1,
            "the queued call takes the flight's error"
        );
        stub.open.add_permits(1);
        assert_eq!(unprepared.prepare(&stub, "a").await, unavailable);
        assert_eq!(stub.calls("a"), 2);
        unprepared.forget("a");
        assert_eq!(unprepared.prepare(&stub, "a").now_or_never(), Some(Ok(())));
        assert_eq!(
            stub.calls("a"),
            2,
            "an index built by another path is not prepared again"
        );
    }

    /// 一个索引长期补建失败时，另一个已建成索引的并发读写全部直接通过，不调用 `ensure_index`。
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_calls_on_a_built_index_do_not_contend_with_a_failing_one() {
        let stub = Arc::new(Stub::new(&["a"], &["a"]));
        let unprepared = Arc::new(unprepared());
        unprepared.prepare(&stub, "b").await.expect("b is built");
        let stuck = {
            let (stub, unprepared) = (stub.clone(), unprepared.clone());
            tokio::spawn(async move { unprepared.prepare(&stub, "a").await })
        };
        let readers: Vec<_> = (0..16)
            .map(|_| {
                let (stub, unprepared) = (stub.clone(), unprepared.clone());
                tokio::spawn(async move {
                    for _ in 0..1_000 {
                        unprepared.prepare(&stub, "b").await.expect("b stays built");
                    }
                })
            })
            .collect();
        tokio::time::timeout(EVENT_LIMIT, futures_util::future::try_join_all(readers))
            .await
            .expect("reads of a built index never wait for a")
            .expect("no reader panicked");
        assert!(!stuck.is_finished(), "a is still waiting for its gate");
        assert_eq!(stub.calls("b"), 1);
        stub.open.add_permits(1);
        let failed = tokio::time::timeout(EVENT_LIMIT, stuck)
            .await
            .expect("a settles")
            .expect("a did not panic");
        assert_eq!(failed, Err(SearchError::Unavailable));
    }
}
