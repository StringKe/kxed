use super::{encode_result, ChildSpec, ErasedReducer, ErasedRunner, GraphScope};
use crate::codec::decode_bounded;
use crate::graph::MapperExecution;
use crate::runtime::Execution;
use crate::{MapContext, MapReduceTask, MapTask, ReduceContext, TaskContext, TaskFuture, TaskMode};
use bytes::Bytes;
use kxed_core::audit::as_actor;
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
    fn child_spec(&self) -> Option<ChildSpec> {
        Some(ChildSpec::of::<T::Child>())
    }

    fn mode(&self) -> TaskMode {
        TaskMode::Map
    }

    fn identity(&self) -> &'static str {
        <T as crate::TaskSpec>::IDENTITY
    }

    fn version(&self) -> u32 {
        <T as crate::TaskSpec>::VERSION
    }

    fn priority(&self) -> crate::TaskPriority {
        <T as crate::TaskSpec>::PRIORITY
    }

    fn execute_mapper(
        &self,
        payload: Bytes,
        context: TaskContext,
        scope: GraphScope,
        result_limit: usize,
    ) -> TaskFuture<'static, MapperExecution> {
        let child = self.child.clone();
        Box::pin(async move {
            let task: T = match decode_bounded(&payload) {
                Ok(task) => task,
                Err(_) => return MapperExecution::Codec,
            };
            let emitter = scope.emitter::<T::Child>(child);
            let actor = context.actor().clone();
            let mapped = async move { task.map(MapContext::new(context, emitter)).await };
            match as_actor(actor, mapped).await {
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
    fn child_spec(&self) -> Option<ChildSpec> {
        Some(ChildSpec::of::<T::Child>())
    }

    fn restore_reducer(&self, state: &[u8]) -> Result<Box<dyn ErasedReducer>, postcard::Error> {
        Ok(Box::new(TypedReducer(decode_bounded::<T>(state)?)))
    }

    fn mode(&self) -> TaskMode {
        TaskMode::MapReduce
    }

    fn identity(&self) -> &'static str {
        <T as crate::TaskSpec>::IDENTITY
    }

    fn version(&self) -> u32 {
        <T as crate::TaskSpec>::VERSION
    }

    fn priority(&self) -> crate::TaskPriority {
        <T as crate::TaskSpec>::PRIORITY
    }

    fn execute_mapper(
        &self,
        payload: Bytes,
        context: TaskContext,
        scope: GraphScope,
        result_limit: usize,
    ) -> TaskFuture<'static, MapperExecution> {
        let child = self.child.clone();
        Box::pin(async move {
            let mut task: T = match decode_bounded(&payload) {
                Ok(task) => task,
                Err(_) => return MapperExecution::Codec,
            };
            let emitter = scope.emitter::<T::Child>(child);
            let actor = context.actor().clone();
            let mapped = async { task.map(MapContext::new(context, emitter)).await };
            match as_actor(actor, mapped).await {
                Ok(()) => MapperExecution::Reducer(Box::new(TypedReducer(task))),
                Err(error) => stage_error(&error, result_limit),
            }
        })
    }
}

struct TypedReducer<T>(T);

impl<T: MapReduceTask> ErasedReducer for TypedReducer<T> {
    fn snapshot(&self, limit: usize) -> Result<Bytes, postcard::Error> {
        crate::codec::encode_bounded(&self.0, limit)
    }

    fn execute(
        self: Box<Self>,
        context: TaskContext,
        scope: GraphScope,
        result_limit: usize,
    ) -> TaskFuture<'static, Execution> {
        Box::pin(async move {
            let task = self.0;
            let source = scope.source::<T::Child>();
            let actor = context.actor().clone();
            let reduced = async move { task.reduce(ReduceContext::new(context, source)).await };
            match as_actor(actor, reduced).await {
                Ok(output) => encode_result(&output, result_limit, Execution::Success),
                Err(error) => encode_result(&error, result_limit, Execution::Reduce),
            }
        })
    }
}

fn stage_error<E: serde::Serialize>(error: &E, limit: usize) -> MapperExecution {
    match crate::codec::encode_bounded(error, limit) {
        Ok(bytes) => MapperExecution::MapError(bytes),
        Err(postcard::Error::SerializeBufferFull) => MapperExecution::ResultTooLarge,
        Err(_) => MapperExecution::Codec,
    }
}
