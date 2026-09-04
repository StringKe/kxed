use super::{encode_result, ErasedReducer, ErasedRunner};
use crate::context::ReduceSource;
use crate::graph::{GraphEmitter, GraphRoot, MapperExecution};
use crate::runtime::Execution;
use crate::{
    ChildOutcomeOf, MapContext, MapReduceTask, MapTask, ReduceContext, TaskContext, TaskFuture,
    TaskMode,
};
use bytes::Bytes;
use std::marker::PhantomData;
use std::sync::Arc;

pub(crate) struct MapRunner<T> {
    child: Arc<dyn ErasedRunner>,
    marker: PhantomData<T>,
}

impl<T> MapRunner<T> {
    pub fn new(child: Arc<dyn ErasedRunner>) -> Self {
        Self {
            child,
            marker: PhantomData,
        }
    }
}

impl<T: MapTask> ErasedRunner for MapRunner<T> {
    fn mode(&self) -> TaskMode {
        TaskMode::Map
    }

    fn identity(&self) -> &'static str {
        <T as crate::TaskSpec>::IDENTITY
    }

    fn version(&self) -> u32 {
        <T as crate::TaskSpec>::VERSION
    }

    fn execute_mapper(
        &self,
        payload: Bytes,
        context: TaskContext,
        root: Arc<GraphRoot>,
        result_limit: usize,
    ) -> TaskFuture<'static, MapperExecution> {
        let child = self.child.clone();
        Box::pin(async move {
            let task: T = match postcard::from_bytes(&payload) {
                Ok(task) => task,
                Err(_) => return MapperExecution::Codec,
            };
            let emitter = Arc::new(GraphEmitter::<T::Child>::new(root, child));
            match task.map(MapContext::new(context, emitter)).await {
                Ok(()) => MapperExecution::Mapped,
                Err(error) => stage_error(&error, result_limit),
            }
        })
    }
}

pub(crate) struct MapReduceRunner<T> {
    child: Arc<dyn ErasedRunner>,
    marker: PhantomData<T>,
}

impl<T> MapReduceRunner<T> {
    pub fn new(child: Arc<dyn ErasedRunner>) -> Self {
        Self {
            child,
            marker: PhantomData,
        }
    }
}

impl<T: MapReduceTask> ErasedRunner for MapReduceRunner<T> {
    fn mode(&self) -> TaskMode {
        TaskMode::MapReduce
    }

    fn identity(&self) -> &'static str {
        <T as crate::TaskSpec>::IDENTITY
    }

    fn version(&self) -> u32 {
        <T as crate::TaskSpec>::VERSION
    }

    fn execute_mapper(
        &self,
        payload: Bytes,
        context: TaskContext,
        root: Arc<GraphRoot>,
        result_limit: usize,
    ) -> TaskFuture<'static, MapperExecution> {
        let child = self.child.clone();
        Box::pin(async move {
            let mut task: T = match postcard::from_bytes(&payload) {
                Ok(task) => task,
                Err(_) => return MapperExecution::Codec,
            };
            let emitter = Arc::new(GraphEmitter::<T::Child>::new(root, child));
            match task.map(MapContext::new(context, emitter)).await {
                Ok(()) => MapperExecution::Reducer(Box::new(TypedReducer(task))),
                Err(error) => stage_error(&error, result_limit),
            }
        })
    }
}

struct TypedReducer<T>(T);

impl<T: MapReduceTask> ErasedReducer for TypedReducer<T> {
    fn execute(
        self: Box<Self>,
        context: TaskContext,
        root: Arc<GraphRoot>,
        result_limit: usize,
    ) -> TaskFuture<'static, Execution> {
        Box::pin(async move {
            let mut task = self.0;
            let source: Arc<dyn ReduceSource<ChildOutcomeOf<T::Child>>> =
                Arc::new(TypedSource::<T::Child>(root, PhantomData));
            match task.reduce(ReduceContext::new(context, source)).await {
                Ok(output) => encode_result(&output, result_limit, Execution::Success),
                Err(error) => encode_result(&error, result_limit, Execution::Reduce),
            }
        })
    }
}

struct TypedSource<C>(Arc<GraphRoot>, PhantomData<C>);

impl<C: crate::NormalTask> ReduceSource<ChildOutcomeOf<C>> for TypedSource<C> {
    fn next(&self) -> TaskFuture<'_, Result<Option<ChildOutcomeOf<C>>, crate::TaskControlError>> {
        let root = self.0.clone();
        Box::pin(async move { root.next_outcome::<C>() })
    }
}

fn stage_error<E: serde::Serialize>(error: &E, limit: usize) -> MapperExecution {
    match crate::codec::encode_bounded(error, limit) {
        Ok(bytes) => MapperExecution::MapError(bytes),
        Err(postcard::Error::SerializeBufferFull) => MapperExecution::ResultTooLarge,
        Err(_) => MapperExecution::Codec,
    }
}
