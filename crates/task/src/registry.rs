use crate::codec::encode_bounded;
use crate::graph::{GraphRoot, MapperExecution};
use crate::runtime::Execution;
use crate::{
    MapReduceTask, MapTask, NormalTask, TaskContext, TaskFuture, TaskMode, TaskSpec,
    MIN_ENCODED_RESULT_BYTES,
};
use bytes::Bytes;
use std::any::TypeId;
use std::collections::HashMap;
use std::fmt::{Display, Formatter};
use std::marker::PhantomData;
use std::sync::{Arc, RwLock};

mod graph;
use graph::{MapReduceRunner, MapRunner};

pub(crate) trait ErasedRunner: Send + Sync {
    fn mode(&self) -> TaskMode;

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
        _root: Arc<GraphRoot>,
        _result_limit: usize,
    ) -> TaskFuture<'static, MapperExecution> {
        Box::pin(async { MapperExecution::Codec })
    }
}

pub(crate) trait ErasedReducer: Send {
    fn execute(
        self: Box<Self>,
        context: TaskContext,
        root: Arc<GraphRoot>,
        result_limit: usize,
    ) -> TaskFuture<'static, Execution>;
}

struct Registration {
    type_id: TypeId,
    identity: &'static str,
    version: u32,
    mode: TaskMode,
    runner: Arc<dyn ErasedRunner>,
}

#[derive(Default)]
pub(crate) struct Registry(RwLock<HashMap<u16, Registration>>);

impl Registry {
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
        entries.insert(
            T::KIND,
            Registration {
                type_id: TypeId::of::<T>(),
                identity: T::IDENTITY,
                version: T::VERSION,
                mode: expected,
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

    pub fn runner_by_kind(&self, kind: u16) -> Option<Arc<dyn ErasedRunner>> {
        self.0
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .get(&kind)
            .map(|entry| entry.runner.clone())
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
    if T::MAX_ENCODED_INPUT_BYTES == 0 || T::MAX_ENCODED_INPUT_BYTES > u32::MAX as usize {
        return Err(TaskRegistrationError::InvalidInputLimit { kind: T::KIND });
    }
    if T::MAX_ENCODED_RESULT_BYTES < MIN_ENCODED_RESULT_BYTES
        || T::MAX_ENCODED_RESULT_BYTES > u32::MAX as usize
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

    fn execute_normal(
        &self,
        payload: Bytes,
        context: TaskContext,
        result_limit: usize,
    ) -> TaskFuture<'static, Execution> {
        Box::pin(async move {
            let task: T = match postcard::from_bytes(&payload) {
                Ok(task) => task,
                Err(_) => return Execution::Codec,
            };
            match task.run(context).await {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskRegistrationError {
    DuplicateKind(u16),
    DuplicateIdentity {
        identity: &'static str,
        version: u32,
    },
    ModeMismatch {
        kind: u16,
        declared: TaskMode,
    },
    ChildNotRegistered {
        kind: u16,
    },
    ChildModeMismatch {
        kind: u16,
        declared: TaskMode,
    },
    ChildTypeMismatch {
        kind: u16,
    },
    ReservedKind {
        kind: u16,
    },
    InvalidIdentity {
        kind: u16,
    },
    InvalidVersion {
        kind: u16,
    },
    InvalidInputLimit {
        kind: u16,
    },
    InvalidResultLimit {
        kind: u16,
    },
}

impl Display for TaskRegistrationError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateKind(kind) => {
                write!(formatter, "Task kind {kind} is already registered")
            }
            Self::DuplicateIdentity { identity, version } => write!(
                formatter,
                "Task identity {identity} version {version} is already registered"
            ),
            Self::ModeMismatch { kind, declared } => write!(
                formatter,
                "Task kind {kind} declares incompatible mode {declared:?}"
            ),
            Self::ChildNotRegistered { kind } => {
                write!(formatter, "Task child kind {kind} is not registered")
            }
            Self::ChildModeMismatch { kind, declared } => write!(
                formatter,
                "Task child kind {kind} has incompatible mode {declared:?}"
            ),
            Self::ChildTypeMismatch { kind } => write!(
                formatter,
                "Task child kind {kind} has an incompatible schema"
            ),
            Self::ReservedKind { kind } => write!(formatter, "Task kind {kind} is reserved"),
            Self::InvalidIdentity { kind } => {
                write!(formatter, "Task kind {kind} has an invalid identity")
            }
            Self::InvalidVersion { kind } => {
                write!(formatter, "Task kind {kind} has an invalid schema version")
            }
            Self::InvalidInputLimit { kind } => {
                write!(formatter, "Task kind {kind} has an invalid input limit")
            }
            Self::InvalidResultLimit { kind } => {
                write!(formatter, "Task kind {kind} has an invalid result limit")
            }
        }
    }
}

impl std::error::Error for TaskRegistrationError {}
