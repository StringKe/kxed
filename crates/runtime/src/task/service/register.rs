use super::TaskService;
use crate::task::{MapReduceTask, MapTask, NormalTask, TaskRegisterError, TaskSpec};

impl TaskService {
    fn check_storage<T: TaskSpec>(&self) -> Result<(), TaskRegisterError> {
        match T::storage_refusal() {
            Some(refused) if !self.inner.durable_storage => Err(refused),
            _ => Ok(()),
        }
    }

    pub fn register_normal<T: NormalTask>(&self) -> Result<(), TaskRegisterError> {
        self.check_storage::<T>()?;
        self.inner.registry.register_normal::<T>()?;
        let queue = self.inner.settings.routed_queue(T::NAME, T::QUEUE);
        if queue != crate::task::DEFAULT_TASK_QUEUE {
            let concurrency = self.inner.settings.queue_concurrency(queue);
            self.inner.runtime.queue_slots.declare(queue, concurrency);
        }
        Ok(())
    }

    pub fn register_map<T: MapTask>(&self) -> Result<(), TaskRegisterError> {
        self.check_storage::<T>()?;
        self.inner.registry.register_map::<T>()
    }

    pub fn register_map_reduce<T: MapReduceTask>(&self) -> Result<(), TaskRegisterError> {
        self.check_storage::<T>()?;
        self.inner.registry.register_map_reduce::<T>()
    }
}
