use crate::{MapChildOutcome, MapContext, MapReport, ReduceContext, TaskContext, TaskMode};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::future::Future;
use std::pin::Pin;

pub type TaskFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type ChildOutcomeOf<C> = MapChildOutcome<<C as TaskSpec>::Output, <C as TaskSpec>::Error>;

pub trait TaskSpec: Serialize + DeserializeOwned + Send + Sync + 'static {
    type Output: Serialize + DeserializeOwned + Send + Sync + 'static;
    type Error: Serialize + DeserializeOwned + Send + Sync + 'static;

    const KIND: u16;
    const IDENTITY: &'static str;
    const VERSION: u32;
    const MODE: TaskMode;
    const MAX_ENCODED_INPUT_BYTES: usize;
    /// 结果上限覆盖 terminal ledger envelope，保证声明容量与实际 wire 所有权一致。
    const MAX_ENCODED_RESULT_BYTES: usize;
}

pub trait NormalTask: TaskSpec {
    fn run(self, context: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>>;
}

pub trait MapTask: TaskSpec<Output = MapReport> {
    type Child: NormalTask;

    fn map(self, context: MapContext<Self::Child>) -> TaskFuture<'static, Result<(), Self::Error>>;
}

pub trait MapReduceTask: TaskSpec {
    type Child: NormalTask;

    fn map<'a>(
        &'a mut self,
        context: MapContext<Self::Child>,
    ) -> TaskFuture<'a, Result<(), Self::Error>>;

    fn reduce<'a>(
        &'a mut self,
        context: ReduceContext<ChildOutcomeOf<Self::Child>>,
    ) -> TaskFuture<'a, Result<Self::Output, Self::Error>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::Cancellation;
    use crate::{InstanceTrigger, TaskId, TaskOrigin};
    use serde::{Deserialize, Serialize};
    use std::sync::Arc;

    #[derive(Serialize, Deserialize)]
    struct Probe(u32);

    impl TaskSpec for Probe {
        type Output = u32;
        type Error = String;

        const KIND: u16 = 7000;
        const IDENTITY: &'static str = "test.probe";
        const VERSION: u32 = 1;
        const MODE: TaskMode = TaskMode::Normal;
        const MAX_ENCODED_INPUT_BYTES: usize = 64;
        const MAX_ENCODED_RESULT_BYTES: usize = 64;
    }

    impl NormalTask for Probe {
        fn run(
            self,
            context: TaskContext,
        ) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
            Box::pin(async move { Ok(self.0 + context.attempt()) })
        }
    }

    #[test]
    fn normal_contract_executes_owned_payload() {
        let context = TaskContext {
            id: TaskId::from_bytes([7; 16]),
            attempt: 3,
            mode: TaskMode::Normal,
            origin: TaskOrigin::Instance(InstanceTrigger::Now),
            deadline: None,
            cancellation: Arc::new(Cancellation::default()),
            idempotency_key: None,
            app: kxed_core::AppCtx::new(Default::default()),
            actor: kxed_core::audit::Actor::system(),
        };
        let result = futures_executor(Probe(4).run(context));
        assert_eq!(result, Ok(7));
    }

    fn futures_executor<T>(mut future: TaskFuture<'_, T>) -> T {
        use std::task::{Context, Poll, Waker};
        let mut context = Context::from_waker(Waker::noop());
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => value,
            Poll::Pending => panic!("probe future unexpectedly pending"),
        }
    }
}
