use super::{encode_result, ChildSpec, ErasedReducer, ErasedRunner, GraphScope};
use crate::codec::{decode_payload, encode_payload, PayloadError};
use crate::graph::MapperExecution;
use crate::runtime::Execution;
use crate::{MapCtx, MapReduceTask, MapTask, ReduceCtx, TaskCtx, TaskFuture, TaskMode};
use bytes::Bytes;
use kxed_core::audit::within_actor;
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

    fn sealer(&self) -> crate::sealed::Sealer {
        crate::sealed::Sealer::of::<T>()
    }

    fn name(&self) -> &'static str {
        <T as crate::TaskSpec>::NAME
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
        context: TaskCtx,
        scope: GraphScope,
        result_limit: usize,
    ) -> TaskFuture<'static, MapperExecution> {
        let child = self.child.clone();
        Box::pin(async move {
            let opened = crate::sealed::open::<T>(context.as_ref(), payload);
            let Ok(task) = opened.and_then(|payload| decode_payload::<T>(&payload)) else {
                return MapperExecution::Codec;
            };
            let emitter = scope.emitter::<T::Child>(child);
            let actor = context.actor().clone();
            let mapped = async move { task.map(&MapCtx::new(context, emitter)).await };
            match within_actor(actor, mapped).await {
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

    fn restore_reducer(
        &self,
        app: &kxed_core::AppCtx,
        state: &[u8],
    ) -> Result<Box<dyn ErasedReducer>, PayloadError> {
        let state = crate::sealed::open::<T>(app, Bytes::copy_from_slice(state))?;
        Ok(Box::new(TypedReducer(decode_payload::<T>(&state)?)))
    }

    fn mode(&self) -> TaskMode {
        TaskMode::MapReduce
    }

    fn sealer(&self) -> crate::sealed::Sealer {
        crate::sealed::Sealer::of::<T>()
    }

    fn name(&self) -> &'static str {
        <T as crate::TaskSpec>::NAME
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
        context: TaskCtx,
        scope: GraphScope,
        result_limit: usize,
    ) -> TaskFuture<'static, MapperExecution> {
        let child = self.child.clone();
        Box::pin(async move {
            let opened = crate::sealed::open::<T>(context.as_ref(), payload);
            let Ok(mut task) = opened.and_then(|payload| decode_payload::<T>(&payload)) else {
                return MapperExecution::Codec;
            };
            let emitter = scope.emitter::<T::Child>(child);
            let actor = context.actor().clone();
            let mapped = async { task.map(&MapCtx::new(context, emitter)).await };
            match within_actor(actor, mapped).await {
                Ok(()) => MapperExecution::Reducer(Box::new(TypedReducer(task))),
                Err(error) => stage_error(&error, result_limit),
            }
        })
    }
}

struct TypedReducer<T>(T);

impl<T: MapReduceTask> ErasedReducer for TypedReducer<T> {
    fn snapshot(&self, app: &kxed_core::AppCtx, limit: usize) -> Result<Bytes, PayloadError> {
        crate::sealed::seal::<T>(app, encode_payload(&self.0, limit)?, limit)
    }

    fn execute(
        self: Box<Self>,
        context: TaskCtx,
        scope: GraphScope,
        result_limit: usize,
    ) -> TaskFuture<'static, Execution> {
        Box::pin(async move {
            let task = self.0;
            let source = scope.source::<T::Child>();
            let actor = context.actor().clone();
            let reduced = async move { task.reduce(&ReduceCtx::new(context, source)).await };
            match within_actor(actor, reduced).await {
                Ok(output) => encode_result(&output, result_limit, Execution::Success),
                Err(error) => encode_result(&error, result_limit, Execution::Reduce),
            }
        })
    }
}

fn stage_error<E: serde::Serialize>(error: &E, limit: usize) -> MapperExecution {
    match encode_payload(error, limit) {
        Ok(bytes) => MapperExecution::MapError(bytes),
        Err(PayloadError::TooLarge) => MapperExecution::ResultTooLarge,
        Err(PayloadError::Invalid) => MapperExecution::Codec,
    }
}
