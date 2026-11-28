use super::{ChildSpec, ErasedReducer, ErasedRunner, GraphScope, Registry};
use crate::task::codec::PayloadError;
use crate::task::graph::MapperExecution;
use crate::task::runtime::Execution;
use crate::task::{TaskCtx, TaskFuture, TaskMode};
use bytes::Bytes;
use kxed_core::FailureClass;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// `TaskSettings::routes`：注册 Normal Task 时据声明名换掉 runner 报告的队列，领取 lane、队列名额与远端执行都经 runner 读到它。
#[derive(Default)]
pub(super) struct Routes(BTreeMap<String, &'static str>);

impl Routes {
    pub(super) fn apply(&self, name: &str, runner: Arc<dyn ErasedRunner>) -> Arc<dyn ErasedRunner> {
        match self.0.get(name) {
            Some(&queue) => Arc::new(Routed {
                inner: runner,
                queue,
            }),
            None => runner,
        }
    }
}

impl Registry {
    pub(crate) fn routed(routes: &BTreeMap<String, String>) -> Self {
        let routes = routes
            .iter()
            .map(|(task, queue)| (task.clone(), intern(queue)))
            .collect();
        Self(Default::default(), Routes(routes))
    }
}

/// 将不同队列名驻留为进程级 `&'static str`，重复构造服务时直接复用已有切片。
fn intern(name: &str) -> &'static str {
    static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut names = NAMES.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(interned) = names.get(name) {
        return interned;
    }
    let interned: &'static str = Box::leak(name.to_owned().into_boxed_str());
    names.insert(interned);
    interned
}

struct Routed {
    inner: Arc<dyn ErasedRunner>,
    queue: &'static str,
}

impl ErasedRunner for Routed {
    fn mode(&self) -> TaskMode {
        self.inner.mode()
    }

    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn version(&self) -> u32 {
        self.inner.version()
    }

    fn priority(&self) -> crate::task::TaskPriority {
        self.inner.priority()
    }

    fn queue(&self) -> Option<&'static str> {
        Some(self.queue)
    }

    fn child_spec(&self) -> Option<ChildSpec> {
        self.inner.child_spec()
    }

    fn max_input_bytes(&self) -> usize {
        self.inner.max_input_bytes()
    }

    fn sealer(&self) -> crate::task::sealed::Sealer {
        self.inner.sealer()
    }

    fn app_middleware(&self) -> bool {
        self.inner.app_middleware()
    }

    fn slow_threshold(&self) -> Option<std::time::Duration> {
        self.inner.slow_threshold()
    }

    fn business_class(&self, error: &[u8]) -> FailureClass {
        self.inner.business_class(error)
    }

    fn business_failure(&self, error: &[u8]) -> Option<(&'static str, String)> {
        self.inner.business_failure(error)
    }

    fn restore_reducer(
        &self,
        app: &kxed_core::AppCtx,
        state: &[u8],
    ) -> Result<Box<dyn ErasedReducer>, PayloadError> {
        self.inner.restore_reducer(app, state)
    }

    fn execute_normal(
        &self,
        payload: Bytes,
        context: TaskCtx,
        result_limit: usize,
    ) -> TaskFuture<'static, Execution> {
        self.inner.execute_normal(payload, context, result_limit)
    }

    fn execute_mapper(
        &self,
        payload: Bytes,
        context: TaskCtx,
        scope: GraphScope,
        result_limit: usize,
    ) -> TaskFuture<'static, MapperExecution> {
        self.inner
            .execute_mapper(payload, context, scope, result_limit)
    }
}
