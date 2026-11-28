use super::ErasedRunner;
use crate::task::context::{ChildEmitter, ReduceSource};
use crate::task::durable::graph::GraphExecution;
use crate::task::graph::{GraphEmitter, GraphRoot};
use crate::task::storage::StoredTaskType;
use crate::task::{ChildOutcomeOf, NormalTask, TaskControlError, TaskFuture};
use std::marker::PhantomData;
use std::sync::Arc;

pub(crate) struct ChildSpec {
    pub declaration: StoredTaskType,
    pub input_limit: usize,
    pub result_limit: usize,
}

impl ChildSpec {
    pub fn of<C: NormalTask>() -> Self {
        Self {
            declaration: StoredTaskType {
                kind: C::KEY,
                name: C::NAME.to_owned(),
                version: C::VERSION,
            },
            input_limit: C::MAX_ENCODED_INPUT_BYTES,
            result_limit: C::MAX_ENCODED_RESULT_BYTES,
        }
    }
}

pub(crate) enum GraphScope {
    Memory(Arc<GraphRoot>),
    Durable(Arc<GraphExecution>),
}

impl GraphScope {
    pub fn emitter<C: NormalTask>(self, runner: Arc<dyn ErasedRunner>) -> Arc<dyn ChildEmitter<C>> {
        match self {
            Self::Memory(root) => Arc::new(GraphEmitter::<C>::new(root, runner)),
            Self::Durable(root) => root.emitter::<C>(),
        }
    }

    pub fn source<C: NormalTask>(self) -> Arc<dyn ReduceSource<ChildOutcomeOf<C>>> {
        match self {
            Self::Memory(root) => Arc::new(MemorySource::<C>(root, PhantomData)),
            Self::Durable(root) => root.source::<C>(),
        }
    }
}

struct MemorySource<C>(Arc<GraphRoot>, PhantomData<C>);

impl<C: NormalTask> ReduceSource<ChildOutcomeOf<C>> for MemorySource<C> {
    fn next(&self) -> TaskFuture<'_, Result<Option<ChildOutcomeOf<C>>, TaskControlError>> {
        Box::pin(async move { self.0.next_outcome::<C>() })
    }
}
