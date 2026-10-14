use crate::codec::PayloadError;
use crate::graph::MapperExecution;
use crate::runtime::Execution;
use crate::{
    MapReduceTask, MapTask, NormalTask, TaskCtx, TaskFuture, TaskMode, TaskSpec,
    MIN_ENCODED_RESULT_BYTES,
};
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
mod scope;
mod stored;
#[cfg(test)]
mod tests;
mod validate;
pub use error::TaskRegistrationError;
use graph::{MapReduceRunner, MapRunner};
pub(crate) use normal::encode_result;
use normal::NormalRunner;
pub(crate) use scope::{ChildSpec, GraphScope};
use validate::validate_spec;

pub(crate) trait ErasedRunner: Send + Sync {
    fn mode(&self) -> TaskMode;

    /// 跨进程执行请求要携带声明 identity 与 VERSION，远端才能 fail-closed 拒绝
    /// schema 分叉；runner 是唯一同时知道键与这两项的地方。
    fn identity(&self) -> &'static str;

    fn version(&self) -> u32;

    /// 声明的默认优先级；提交未指定优先级、Cron occurrence 与持久记录之外的入口都用它。
    fn priority(&self) -> crate::TaskPriority;

    /// Normal Task 所属的队列；图 root 不受队列并发约束。
    fn queue(&self) -> Option<&'static str> {
        None
    }

    fn child_spec(&self) -> Option<ChildSpec> {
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

    fn restore_reducer(&self, _state: &[u8]) -> Result<Box<dyn ErasedReducer>, PayloadError> {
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
    fn snapshot(&self, limit: usize) -> Result<Bytes, PayloadError>;

    fn execute(
        self: Box<Self>,
        context: TaskCtx,
        scope: GraphScope,
        result_limit: usize,
    ) -> TaskFuture<'static, Execution>;
}

/// 主 identity 与每个别名各占一条，共享同一个 runner；别名条目让改名前写下的持久记录仍能被领取和执行。
#[derive(Clone)]
struct Registration {
    type_id: TypeId,
    identity: &'static str,
    primary: &'static str,
    primary_key: u64,
    version: u32,
    mode: TaskMode,
    max_input_bytes: usize,
    max_result_bytes: usize,
    dead_letter: bool,
    failed_hook: bool,
    rate: Option<crate::TaskRate>,
    global_concurrency: Option<u32>,
    runner: Arc<dyn ErasedRunner>,
}

/// 跨进程 cron 模板落地需要的全部本地声明事实：wire 上只带键、identity 与
/// VERSION，其余（TypeId 与两个上限）必须由接收侧自己的注册表提供。
pub(crate) struct CronTarget {
    pub kind: u64,
    pub runner: Arc<dyn ErasedRunner>,
    pub identity: &'static str,
    pub type_id: TypeId,
    pub max_input_bytes: usize,
    pub max_result_bytes: usize,
    pub dead_letter: bool,
    pub failed_hook: bool,
}

#[derive(Default)]
pub(crate) struct Registry(RwLock<HashMap<u64, Registration>>);

impl Registry {
    pub(crate) fn stored_declarations(
        &self,
        graph: Option<bool>,
    ) -> Vec<crate::storage::StoredTaskType> {
        self.0
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .filter(|(_, registration)| {
                graph.is_none_or(|graph| graph == (registration.mode != TaskMode::Normal))
            })
            .map(|(kind, registration)| crate::storage::StoredTaskType {
                kind: *kind,
                name: registration.identity.to_owned(),
                version: registration.version,
            })
            .collect()
    }

    pub fn register_normal<T: NormalTask>(&self) -> Result<(), TaskRegistrationError> {
        validate_spec::<T>()?;
        self.insert::<T>(TaskMode::Normal, Arc::new(NormalRunner::<T>(PhantomData)))
    }

    pub fn register_map<T: MapTask>(&self) -> Result<(), TaskRegistrationError> {
        validate_spec::<T>()?;
        validate_spec::<T::Child>()?;
        let child = self.checked_child::<T::Child>()?;
        self.insert::<T>(TaskMode::Map, Arc::new(MapRunner::<T>::new(child)))
    }

    pub fn register_map_reduce<T: MapReduceTask>(&self) -> Result<(), TaskRegistrationError> {
        validate_spec::<T>()?;
        validate_spec::<T::Child>()?;
        let child = self.checked_child::<T::Child>()?;
        self.insert::<T>(
            TaskMode::MapReduce,
            Arc::new(MapReduceRunner::<T>::new(child)),
        )
    }

    fn checked_child<C: NormalTask>(&self) -> Result<Arc<dyn ErasedRunner>, TaskRegistrationError> {
        let key = C::KEY;
        let entries = self.0.read().unwrap_or_else(|error| error.into_inner());
        let Some(entry) = entries.get(&key) else {
            return Err(TaskRegistrationError::ChildNotRegistered { key });
        };
        if entry.mode != TaskMode::Normal {
            return Err(TaskRegistrationError::ChildModeMismatch {
                key,
                declared: entry.mode,
            });
        }
        if entry.type_id != TypeId::of::<C>()
            || entry.identity != C::NAME
            || entry.version != C::VERSION
        {
            return Err(TaskRegistrationError::ChildTypeMismatch { key });
        }
        if entry.dead_letter {
            return Err(TaskRegistrationError::DeadLetterNotNormal { key });
        }
        Ok(entry.runner.clone())
    }

    fn insert<T: TaskSpec>(
        &self,
        expected: TaskMode,
        runner: Arc<dyn ErasedRunner>,
    ) -> Result<(), TaskRegistrationError> {
        let key = T::KEY;
        if T::MODE != expected {
            return Err(TaskRegistrationError::ModeMismatch {
                key,
                declared: T::MODE,
            });
        }
        let mut entries = self.0.write().unwrap_or_else(|error| error.into_inner());
        let names = std::iter::once((key, T::NAME))
            .chain(
                T::ALIASES
                    .iter()
                    .map(|alias| (crate::key_of(alias), *alias)),
            )
            .collect::<Vec<_>>();
        for (name_key, name) in &names {
            if entries.contains_key(name_key) {
                return Err(TaskRegistrationError::DuplicateKey(*name_key));
            }
            if entries.values().any(|entry| entry.identity == *name) {
                return Err(TaskRegistrationError::DuplicateName {
                    name,
                    version: T::VERSION,
                });
            }
        }
        // 领取与 Cron 扫描一次携带全部声明，超出存储请求上限的注册必须在启动前拒绝。
        if entries.len() + names.len() > crate::storage::MAX_STORE_DECLARATIONS {
            return Err(TaskRegistrationError::TooManyDeclarations { key });
        }
        let registration = Registration {
            type_id: TypeId::of::<T>(),
            identity: T::NAME,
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
        for (name_key, identity) in names {
            entries.insert(
                name_key,
                Registration {
                    identity,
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
            && entry.identity == T::NAME
            && entry.version == T::VERSION
            && entry.mode == T::MODE)
            .then(|| entry.runner.clone())
    }

    /// 名字或别名所属声明的全部存储类型，主名在前、别名随后；改名前按别名写下的记录要靠后者读到。名字未注册时为空。
    pub fn declared_types(&self, name: &str) -> Vec<crate::storage::StoredTaskType> {
        let entries = self.0.read().unwrap_or_else(|error| error.into_inner());
        let Some(primary) = entries.values().find(|entry| entry.identity == name) else {
            return Vec::new();
        };
        let mut types: Vec<_> = entries
            .iter()
            .filter(|(_, entry)| entry.primary_key == primary.primary_key)
            .map(|(kind, entry)| crate::storage::StoredTaskType {
                kind: *kind,
                name: entry.identity.to_owned(),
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

    /// `identity` 可以是别名：返回的 identity 是主 identity，新写入的记录不再使用旧名。
    pub fn cron_target(&self, kind: u64, identity: &str, version: u32) -> Option<CronTarget> {
        let entries = self.0.read().unwrap_or_else(|error| error.into_inner());
        let entry = entries.get(&kind)?;
        (entry.identity == identity && entry.version == version).then(|| CronTarget {
            kind: entry.primary_key,
            runner: entry.runner.clone(),
            identity: entry.primary,
            type_id: entry.type_id,
            max_input_bytes: entry.max_input_bytes,
            max_result_bytes: entry.max_result_bytes,
            dead_letter: entry.dead_letter,
            failed_hook: entry.failed_hook,
        })
    }

    /// 远端执行也服从接收端声明的 schema 和容量，不能只依赖 coordinator 校验。
    pub fn normal_runner_for(
        &self,
        kind: u64,
        identity: &str,
        version: u32,
        payload_bytes: usize,
        result_limit: usize,
    ) -> Result<Arc<dyn ErasedRunner>, crate::RemoteRejection> {
        let entries = self.0.read().unwrap_or_else(|error| error.into_inner());
        let entry = entries
            .get(&kind)
            .ok_or(crate::RemoteRejection::NoExecutor)?;
        if entry.identity != identity
            || entry.version != version
            || entry.mode != TaskMode::Normal
            || payload_bytes > entry.max_input_bytes
            || !(MIN_ENCODED_RESULT_BYTES..=entry.max_result_bytes).contains(&result_limit)
        {
            return Err(crate::RemoteRejection::SchemaMismatch);
        }
        Ok(entry.runner.clone())
    }
}
