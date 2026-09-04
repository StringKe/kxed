mod driver;
mod error;
mod routing;
mod runtime;

pub use error::MapReduceError;
pub use runtime::MAX_MAP_REDUCE_DEADLINE_LIMIT;
pub(crate) use runtime::{MapReduceRuntime, MapReduceSettings};

use serde::de::DeserializeOwned;
use serde::Serialize;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::Notify;

#[doc(hidden)]
pub type MapperFuture<Output, Error> =
    Pin<Box<dyn Future<Output = Result<Output, Error>> + Send + 'static>>;
type MapperMarker<Input, Output, Error> = PhantomData<fn(Input) -> Result<Output, Error>>;
type ReductionFuture<Accumulator, MapperError, ReducerError> = Pin<
    Box<dyn Future<Output = Result<Accumulator, MapReduceError<MapperError, ReducerError>>> + Send>,
>;

pub struct Mapper<Input, Output, Error> {
    kind: u16,
    /// partition 走的是同一条 dispatch wire，信封必须带上同一组 identity 与
    /// version，否则跨进程 map 会绕过接收侧的 schema fail-closed。
    identity: &'static str,
    version: u32,
    local: fn(Input) -> MapperFuture<Output, Error>,
    marker: MapperMarker<Input, Output, Error>,
}

impl<Input, Output, Error> Copy for Mapper<Input, Output, Error> {}

impl<Input, Output, Error> Clone for Mapper<Input, Output, Error> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Input, Output, Error> Mapper<Input, Output, Error> {
    #[doc(hidden)]
    pub const fn __new(
        kind: u16,
        identity: &'static str,
        version: u32,
        local: fn(Input) -> MapperFuture<Output, Error>,
    ) -> Self {
        Self {
            kind,
            identity,
            version,
            local,
            marker: PhantomData,
        }
    }
}

pub struct MapReduce<Input, Output, Error> {
    mapper: Mapper<Input, Output, Error>,
    deadline: Option<Duration>,
    max_in_flight: Option<usize>,
}

impl<Input, Output, Error> MapReduce<Input, Output, Error> {
    pub fn new(mapper: Mapper<Input, Output, Error>) -> Self {
        Self {
            mapper,
            deadline: None,
            max_in_flight: None,
        }
    }

    pub fn deadline(mut self, deadline: Duration) -> Self {
        self.deadline = Some(deadline);
        self
    }

    pub fn max_in_flight(mut self, max_in_flight: usize) -> Self {
        self.max_in_flight = Some(max_in_flight);
        self
    }

    pub fn run<Inputs, Accumulator, Reducer, ReducerError>(
        self,
        inputs: Inputs,
        initial: Accumulator,
        reducer: Reducer,
    ) -> MapReduceRun<Accumulator, Error, ReducerError>
    where
        Input: Serialize + DeserializeOwned + Send + 'static,
        Output: Serialize + DeserializeOwned + Send + 'static,
        Error: Serialize + DeserializeOwned + Send + 'static,
        Inputs: IntoIterator<Item = Input> + Send + 'static,
        Inputs::IntoIter: Send + 'static,
        Accumulator: Send + 'static,
        Reducer: FnMut(Accumulator, Output) -> Result<Accumulator, ReducerError> + Send + 'static,
        ReducerError: Send + 'static,
    {
        let cancellation = Arc::new(Cancellation::new());
        let cancel = MapReduceCancel {
            inner: cancellation.clone(),
        };
        let future = driver::run(
            self.mapper,
            inputs,
            initial,
            reducer,
            self.deadline,
            self.max_in_flight,
            cancellation,
        );
        MapReduceRun {
            future: Box::pin(future),
            cancel,
        }
    }
}

#[derive(Clone)]
pub struct MapReduceCancel {
    inner: Arc<Cancellation>,
}

impl MapReduceCancel {
    pub fn cancel(&self) {
        self.inner.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.is_cancelled()
    }
}

pub struct MapReduceRun<Accumulator, MapperError, ReducerError> {
    future: ReductionFuture<Accumulator, MapperError, ReducerError>,
    cancel: MapReduceCancel,
}

impl<Accumulator, MapperError, ReducerError> MapReduceRun<Accumulator, MapperError, ReducerError> {
    pub fn cancel_handle(&self) -> MapReduceCancel {
        self.cancel.clone()
    }
}

impl<Accumulator, MapperError, ReducerError> Future
    for MapReduceRun<Accumulator, MapperError, ReducerError>
{
    type Output = Result<Accumulator, MapReduceError<MapperError, ReducerError>>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        self.future.as_mut().poll(context)
    }
}

impl<Accumulator, MapperError, ReducerError> Drop
    for MapReduceRun<Accumulator, MapperError, ReducerError>
{
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub(super) struct Cancellation {
    cancelled: AtomicBool,
    notify: Notify,
}

impl Cancellation {
    fn new() -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            notify: Notify::new(),
        }
    }

    fn cancel(&self) {
        if !self.cancelled.swap(true, Ordering::AcqRel) {
            self.notify.notify_waiters();
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    async fn cancelled(&self) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}
