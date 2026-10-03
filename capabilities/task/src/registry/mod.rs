use crate::codec::{decode_bounded, encode_bounded};
use crate::graph::MapperExecution;
use crate::runtime::Execution;
use crate::{
    MapReduceTask, MapTask, NormalTask, TaskContext, TaskFuture, TaskMode, TaskSpec,
    MAX_REMOTE_ENCODED_BYTES, MIN_ENCODED_RESULT_BYTES, REPLY_ENVELOPE_OVERHEAD,
    REQUEST_ENVELOPE_OVERHEAD,
};
use bytes::Bytes;
use kxed_core::audit::as_actor;
use std::any::TypeId;
use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::{Arc, RwLock};

mod error;
mod graph;
mod scope;
mod stored;
#[cfg(test)]
mod tests;
pub use error::TaskRegistrationError;
use graph::{MapReduceRunner, MapRunner};
pub(crate) use scope::{ChildSpec, GraphScope};

pub(crate) trait ErasedRunner: Send + Sync {
    fn mode(&self) -> TaskMode;

    /// 跨进程执行请求要携带声明 identity 与 VERSION，远端才能 fail-closed 拒绝
    /// schema 分叉；runner 是唯一同时知道 kind 与这两项的地方。
    fn identity(&self) -> &'static str;

    fn version(&self) -> u32;

    fn child_spec(&self) -> Option<ChildSpec> {
        None
    }

    /// 远端执行回来的业务错误也由 coordinator 本地同 kind 的声明判定，wire 不带这一位。
    fn business_retryable(&self, _error: &[u8]) -> bool {
        true
    }

    fn restore_reducer(&self, _state: &[u8]) -> Result<Box<dyn ErasedReducer>, postcard::Error> {
        Err(postcard::Error::DeserializeBadEnum)
    }

    fn execute_normal(
        &self,
        _payload: Bytes,
        _context: TaskContext,
        _result_limit: usize,
    ) -> TaskFuture<'static, Execution> {
        Box::pin(async { Execution::Codec })
    }

    fn execute_mapper(
        &self,
        _payload: Bytes,
        _context: TaskContext,
        _scope: GraphScope,
        _result_limit: usize,
    ) -> TaskFuture<'static, MapperExecution> {
        Box::pin(async { MapperExecution::Codec })
    }
}

pub(crate) trait ErasedReducer: Send {
    fn snapshot(&self, limit: usize) -> Result<Bytes, postcard::Error>;

    fn execute(
        self: Box<Self>,
        context: TaskContext,
        scope: GraphScope,
        result_limit: usize,
    ) -> TaskFuture<'static, Execution>;
}

struct Registration {
    type_id: TypeId,
    identity: &'static str,
    version: u32,
    mode: TaskMode,
    max_input_bytes: usize,
    max_result_bytes: usize,
    runner: Arc<dyn ErasedRunner>,
}

/// 跨进程 cron 模板落地需要的全部本地声明事实：wire 上只带 kind、identity 与
/// VERSION，其余（TypeId 与两个上限）必须由接收侧自己的注册表提供。
pub(crate) struct CronTarget {
    pub kind: u16,
    pub runner: Arc<dyn ErasedRunner>,
    pub identity: &'static str,
    pub type_id: TypeId,
    pub max_input_bytes: usize,
    pub max_result_bytes: usize,
}

#[derive(Default)]
pub(crate) struct Registry(RwLock<HashMap<u16, Registration>>);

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
                identity: registration.identity.to_owned(),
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
        let entries = self.0.read().unwrap_or_else(|error| error.into_inner());
        let Some(entry) = entries.get(&C::KIND) else {
            return Err(TaskRegistrationError::ChildNotRegistered { kind: C::KIND });
        };
        if entry.mode != TaskMode::Normal {
            return Err(TaskRegistrationError::ChildModeMismatch {
                kind: C::KIND,
                declared: entry.mode,
            });
        }
        if entry.type_id != TypeId::of::<C>()
            || entry.identity != C::IDENTITY
            || entry.version != C::VERSION
        {
            return Err(TaskRegistrationError::ChildTypeMismatch { kind: C::KIND });
        }
        Ok(entry.runner.clone())
    }

    fn insert<T: TaskSpec>(
        &self,
        expected: TaskMode,
        runner: Arc<dyn ErasedRunner>,
    ) -> Result<(), TaskRegistrationError> {
        if T::MODE != expected {
            return Err(TaskRegistrationError::ModeMismatch {
                kind: T::KIND,
                declared: T::MODE,
            });
        }
        let mut entries = self.0.write().unwrap_or_else(|error| error.into_inner());
        if entries.contains_key(&T::KIND) {
            return Err(TaskRegistrationError::DuplicateKind(T::KIND));
        }
        if entries.values().any(|entry| entry.identity == T::IDENTITY) {
            return Err(TaskRegistrationError::DuplicateIdentity {
                identity: T::IDENTITY,
                version: T::VERSION,
            });
        }
        // 领取与 Cron 扫描一次携带全部声明，超出存储请求上限的注册必须在启动前拒绝。
        if entries.len() >= crate::storage::MAX_STORE_DECLARATIONS {
            return Err(TaskRegistrationError::TooManyDeclarations { kind: T::KIND });
        }
        entries.insert(
            T::KIND,
            Registration {
                type_id: TypeId::of::<T>(),
                identity: T::IDENTITY,
                version: T::VERSION,
                mode: expected,
                max_input_bytes: T::MAX_ENCODED_INPUT_BYTES,
                max_result_bytes: T::MAX_ENCODED_RESULT_BYTES,
                runner,
            },
        );
        Ok(())
    }

    pub fn runner<T: TaskSpec>(&self) -> Option<Arc<dyn ErasedRunner>> {
        let entries = self.0.read().unwrap_or_else(|error| error.into_inner());
        let entry = entries.get(&T::KIND)?;
        (entry.type_id == TypeId::of::<T>()
            && entry.identity == T::IDENTITY
            && entry.version == T::VERSION
            && entry.mode == T::MODE)
            .then(|| entry.runner.clone())
    }

    pub fn cron_target(&self, kind: u16, identity: &str, version: u32) -> Option<CronTarget> {
        let entries = self.0.read().unwrap_or_else(|error| error.into_inner());
        let entry = entries.get(&kind)?;
        (entry.identity == identity && entry.version == version).then(|| CronTarget {
            kind,
            runner: entry.runner.clone(),
            identity: entry.identity,
            type_id: entry.type_id,
            max_input_bytes: entry.max_input_bytes,
            max_result_bytes: entry.max_result_bytes,
        })
    }

    /// 远端执行也服从接收端声明的 schema 和容量，不能只依赖 coordinator 校验。
    pub fn normal_runner_for(
        &self,
        kind: u16,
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

fn validate_spec<T: TaskSpec>() -> Result<(), TaskRegistrationError> {
    if T::KIND <= 31 {
        return Err(TaskRegistrationError::ReservedKind { kind: T::KIND });
    }
    if T::IDENTITY.is_empty()
        || T::IDENTITY.len() > 256
        || !T::IDENTITY.is_ascii()
        || T::IDENTITY.bytes().any(|byte| byte.is_ascii_whitespace())
    {
        return Err(TaskRegistrationError::InvalidIdentity { kind: T::KIND });
    }
    if T::VERSION == 0 {
        return Err(TaskRegistrationError::InvalidVersion { kind: T::KIND });
    }
    // N=1 与 N>1 共用声明上限，输入与完整执行信封必须能够装进同一帧。
    if T::MAX_ENCODED_INPUT_BYTES == 0
        || T::MAX_ENCODED_INPUT_BYTES > MAX_REMOTE_ENCODED_BYTES - REQUEST_ENVELOPE_OVERHEAD
    {
        return Err(TaskRegistrationError::InvalidInputLimit { kind: T::KIND });
    }
    // 结果还要再套一层 RemoteExecuteReply：满额声明必须留出信封开销，
    // 否则远端编不出应答，coordinator 只能按「未尝试」处置。
    if T::MAX_ENCODED_RESULT_BYTES < MIN_ENCODED_RESULT_BYTES
        || T::MAX_ENCODED_RESULT_BYTES > MAX_REMOTE_ENCODED_BYTES - REPLY_ENVELOPE_OVERHEAD
    {
        return Err(TaskRegistrationError::InvalidResultLimit { kind: T::KIND });
    }
    Ok(())
}

struct NormalRunner<T>(PhantomData<T>);

impl<T: NormalTask> ErasedRunner for NormalRunner<T> {
    fn mode(&self) -> TaskMode {
        TaskMode::Normal
    }

    fn identity(&self) -> &'static str {
        T::IDENTITY
    }

    fn version(&self) -> u32 {
        T::VERSION
    }

    /// 解不开的错误交给 `RetryPolicy` 决定，不凭猜测把它标成永久失败。
    fn business_retryable(&self, error: &[u8]) -> bool {
        match decode_bounded::<T::Error>(error) {
            Ok(error) => T::is_retryable(&error),
            Err(_) => true,
        }
    }

    fn execute_normal(
        &self,
        payload: Bytes,
        context: TaskContext,
        result_limit: usize,
    ) -> TaskFuture<'static, Execution> {
        Box::pin(async move {
            let task: T = match decode_bounded(&payload) {
                Ok(task) => task,
                Err(_) => return Execution::Codec,
            };
            let actor = context.actor().clone();
            match as_actor(actor, async move { task.run(context).await }).await {
                Ok(output) => encode_result(&output, result_limit, Execution::Success),
                Err(error) => encode_result(&error, result_limit, Execution::Business),
            }
        })
    }
}

pub(crate) fn encode_result<T: serde::Serialize>(
    value: &T,
    limit: usize,
    success: impl FnOnce(Bytes) -> Execution,
) -> Execution {
    match encode_bounded(value, limit) {
        Ok(bytes) => success(bytes),
        Err(postcard::Error::SerializeBufferFull) => Execution::ResultTooLarge,
        Err(_) => Execution::Codec,
    }
}
