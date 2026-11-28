use crate::task::codec::PayloadError;
use crate::task::graph::MapperExecution;
use crate::task::runtime::Execution;
use crate::task::{MapReduceTask, MapTask, NormalTask, TaskCtx, TaskFuture, TaskMode, TaskSpec};
use bytes::Bytes;
use kxed_core::FailureClass;
use std::any::TypeId;
use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::{Arc, RwLock};

mod error;
mod graph;
mod hook;
mod normal;
mod routes;
mod scope;
mod stored;
#[cfg(test)]
mod tests;
mod validate;
pub use error::TaskRegisterError;
use graph::{MapReduceRunner, MapRunner};
pub(crate) use normal::encode_result;
use normal::NormalRunner;
pub(crate) use scope::{ChildSpec, GraphScope};
use validate::validate_spec;

pub(crate) trait ErasedRunner: Send + Sync {
    fn mode(&self) -> TaskMode;

    /// 跨进程执行请求携带声明名与 VERSION，供远端核对并拒绝 schema 分叉。
    fn name(&self) -> &'static str;

    fn version(&self) -> u32;

    /// 声明的默认优先级；提交未指定优先级、Cron occurrence 与持久记录之外的入口都用它。
    fn priority(&self) -> crate::task::TaskPriority;

    /// Normal Task 所属的队列；图 root 不受队列并发约束。
    fn queue(&self) -> Option<&'static str> {
        None
    }

    fn child_spec(&self) -> Option<ChildSpec> {
        None
    }

    /// 声明的 `max_input`，`TaskCtx::checkpoint` 的进度同样受它约束。
    fn max_input_bytes(&self) -> usize {
        crate::task::MAX_TASK_INPUT_BYTES
    }

    /// 声明的加解密入口；`encrypted` 声明的检查点进度与输入一样以密文落库。
    fn sealer(&self) -> crate::task::sealed::Sealer;

    /// `TaskSpec::APP_MIDDLEWARE`：框架自己的 Task 不经过应用登记的中间件。
    fn app_middleware(&self) -> bool {
        true
    }

    /// 声明的 `TaskSpec::SLOW_THRESHOLD`；`None` 时 attempt 按 `tasks.slow_threshold` 判定。
    fn slow_threshold(&self) -> Option<std::time::Duration> {
        None
    }

    /// 远端执行回来的业务错误也由 coordinator 本地同键的声明分类，wire 不带分类。
    fn business_class(&self, _error: &[u8]) -> FailureClass {
        FailureClass::Indeterminate
    }

    /// 死信列表展示业务错误的 code 与文本；没有 `CallFailure` 的错误类型给不出这两项。
    fn business_failure(&self, _error: &[u8]) -> Option<(&'static str, String)> {
        None
    }

    fn restore_reducer(
        &self,
        _app: &kxed_core::AppCtx,
        _state: &[u8],
    ) -> Result<Box<dyn ErasedReducer>, PayloadError> {
        Err(PayloadError::Invalid)
    }

    fn execute_normal(
        &self,
        _payload: Bytes,
        _context: TaskCtx,
        _result_limit: usize,
    ) -> TaskFuture<'static, Execution> {
        Box::pin(async { Execution::Codec })
    }

    fn execute_mapper(
        &self,
        _payload: Bytes,
        _context: TaskCtx,
        _scope: GraphScope,
        _result_limit: usize,
    ) -> TaskFuture<'static, MapperExecution> {
        Box::pin(async { MapperExecution::Codec })
    }
}

pub(crate) trait ErasedReducer: Send {
    /// 写进 `checkpoint_graph_map` 的 reducer 状态；加密声明的状态同输入一样加密。
    fn snapshot(&self, app: &kxed_core::AppCtx, limit: usize) -> Result<Bytes, PayloadError>;

    fn execute(
        self: Box<Self>,
        context: TaskCtx,
        scope: GraphScope,
        result_limit: usize,
    ) -> TaskFuture<'static, Execution>;
}

/// 主名称与各个别名分别注册一条记录并共享同一个 `runner`，使按别名持久化的任务记录可正常领取执行。
#[derive(Clone)]
struct Registration {
    type_id: TypeId,
    name: &'static str,
    primary: &'static str,
    primary_key: u64,
    version: u32,
    mode: TaskMode,
    max_input_bytes: usize,
    max_result_bytes: usize,
    dead_letter: bool,
    failed_hook: bool,
    rate: Option<crate::task::TaskRate>,
    global_concurrency: Option<u32>,
    runner: Arc<dyn ErasedRunner>,
}

/// 跨进程 cron 模板落地所需的本地声明信息；传输帧仅带键、声明名与 VERSION，TypeId 与容量上限由接收侧注册表提供。
pub(crate) struct CronTarget {
    pub kind: u64,
    pub runner: Arc<dyn ErasedRunner>,
    pub name: &'static str,
    pub type_id: TypeId,
    pub max_input_bytes: usize,
    pub max_result_bytes: usize,
    pub dead_letter: bool,
    pub failed_hook: bool,
}

#[derive(Default)]
pub(crate) struct Registry(RwLock<HashMap<u64, Registration>>, routes::Routes);

impl Registry {
    pub(crate) fn stored_declarations(
        &self,
        graph: Option<bool>,
    ) -> Vec<crate::task::storage::StoredTaskType> {
        self.0
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .filter(|(_, registration)| {
                graph.is_none_or(|graph| graph == (registration.mode != TaskMode::Normal))
            })
            .map(
                |(kind, registration)| crate::task::storage::StoredTaskType {
                    kind: *kind,
                    name: registration.name.to_owned(),
                    version: registration.version,
                },
            )
            .collect()
    }

    pub fn register_normal<T: NormalTask>(&self) -> Result<(), TaskRegisterError> {
        validate_spec::<T>()?;
        let runner = self
            .1
            .apply(T::NAME, Arc::new(NormalRunner::<T>(PhantomData)));
        self.insert::<T>(TaskMode::Normal, runner)
    }

    pub fn register_map<T: MapTask>(&self) -> Result<(), TaskRegisterError> {
        validate_spec::<T>()?;
        validate_spec::<T::Child>()?;
        let child = self.checked_child::<T::Child>()?;
        self.insert::<T>(TaskMode::Map, Arc::new(MapRunner::<T>::new(child)))
    }

    pub fn register_map_reduce<T: MapReduceTask>(&self) -> Result<(), TaskRegisterError> {
        validate_spec::<T>()?;
        validate_spec::<T::Child>()?;
        let child = self.checked_child::<T::Child>()?;
        self.insert::<T>(
            TaskMode::MapReduce,
            Arc::new(MapReduceRunner::<T>::new(child)),
        )
    }

    fn checked_child<C: NormalTask>(&self) -> Result<Arc<dyn ErasedRunner>, TaskRegisterError> {
        let key = C::KEY;
        let entries = self.0.read().unwrap_or_else(|error| error.into_inner());
        let Some(entry) = entries.get(&key) else {
            return Err(TaskRegisterError::ChildNotRegistered { key });
        };
        if entry.mode != TaskMode::Normal {
            return Err(TaskRegisterError::ChildModeMismatch {
                key,
                declared: entry.mode,
            });
        }
        if entry.type_id != TypeId::of::<C>()
            || entry.name != C::NAME
            || entry.version != C::VERSION
        {
            return Err(TaskRegisterError::ChildTypeMismatch { key });
        }
        if entry.dead_letter {
            return Err(TaskRegisterError::DeadLetterNotNormal { key });
        }
        Ok(entry.runner.clone())
    }

    fn insert<T: TaskSpec>(
        &self,
        expected: TaskMode,
        runner: Arc<dyn ErasedRunner>,
    ) -> Result<(), TaskRegisterError> {
        let key = T::KEY;
        if T::MODE != expected {
            return Err(TaskRegisterError::ModeMismatch {
                key,
                declared: T::MODE,
            });
        }
        let mut entries = self.0.write().unwrap_or_else(|error| error.into_inner());
        let names = std::iter::once((key, T::NAME))
            .chain(
                T::ALIASES
                    .iter()
                    .map(|alias| (crate::task::key_of(alias), *alias)),
            )
            .collect::<Vec<_>>();
        for (name_key, name) in &names {
            if entries.contains_key(name_key) {
                return Err(TaskRegisterError::DuplicateKey(*name_key));
            }
            if entries.values().any(|entry| entry.name == *name) {
                return Err(TaskRegisterError::DuplicateName {
                    name,
                    version: T::VERSION,
                });
            }
        }
        // 领取与 Cron 扫描一次携带全部声明，超出存储请求上限的注册必须在启动前拒绝。
        if entries.len() + names.len() > crate::task::storage::MAX_STORE_DECLARATIONS {
            return Err(TaskRegisterError::TooManyDeclarations { key });
        }
        let registration = Registration {
            type_id: TypeId::of::<T>(),
            name: T::NAME,
            primary: T::NAME,
            primary_key: key,
            version: T::VERSION,
            mode: expected,
            max_input_bytes: T::MAX_ENCODED_INPUT_BYTES,
            max_result_bytes: T::MAX_ENCODED_RESULT_BYTES,
            dead_letter: T::DEAD_LETTER,
            failed_hook: T::FAILED_HOOK,
            rate: T::RATE,
            global_concurrency: T::GLOBAL_CONCURRENCY,
            runner,
        };
        for (name_key, name) in names {
            entries.insert(
                name_key,
                Registration {
                    name,
                    ..registration.clone()
                },
            );
        }
        Ok(())
    }

    pub fn runner<T: TaskSpec>(&self) -> Option<Arc<dyn ErasedRunner>> {
        let entries = self.0.read().unwrap_or_else(|error| error.into_inner());
        let entry = entries.get(&T::KEY)?;
        (entry.type_id == TypeId::of::<T>()
            && entry.name == T::NAME
            && entry.version == T::VERSION
            && entry.mode == T::MODE)
            .then(|| entry.runner.clone())
    }

    /// 返回名称或别名所属声明的全部存储类型（主名称在前、别名在后）；未注册时返回空切片。
    pub fn declared_types(&self, name: &str) -> Vec<crate::task::storage::StoredTaskType> {
        let entries = self.0.read().unwrap_or_else(|error| error.into_inner());
        let Some(primary) = entries.values().find(|entry| entry.name == name) else {
            return Vec::new();
        };
        let mut types: Vec<_> = entries
            .iter()
            .filter(|(_, entry)| entry.primary_key == primary.primary_key)
            .map(|(kind, entry)| crate::task::storage::StoredTaskType {
                kind: *kind,
                name: entry.name.to_owned(),
                version: entry.version,
            })
            .collect();
        types.sort_by_key(|stored| stored.kind != primary.primary_key);
        types
    }

    pub fn business_failure(&self, kind: u64, error: &[u8]) -> Option<(&'static str, String)> {
        let entries = self.0.read().unwrap_or_else(|error| error.into_inner());
        entries.get(&kind)?.runner.business_failure(error)
    }

    /// 解析 Cron 模板对应的本地声明信息；传入别名时 `CronTarget::name` 统一归一化为主名称。
    pub fn cron_target(&self, kind: u64, name: &str, version: u32) -> Option<CronTarget> {
        let entries = self.0.read().unwrap_or_else(|error| error.into_inner());
        let entry = entries.get(&kind)?;
        (entry.name == name && entry.version == version).then(|| CronTarget {
            kind: entry.primary_key,
            runner: entry.runner.clone(),
            name: entry.primary,
            type_id: entry.type_id,
            max_input_bytes: entry.max_input_bytes,
            max_result_bytes: entry.max_result_bytes,
            dead_letter: entry.dead_letter,
            failed_hook: entry.failed_hook,
        })
    }
}
