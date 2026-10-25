use super::control::LocalControl;
use super::TaskService;
use crate::entry::Entry;
use crate::handle::TaskControl;
use crate::{TaskHandle, TaskLookupError, TaskSpec};
use std::any::TypeId;
use std::marker::PhantomData;
use std::sync::Arc;

impl TaskService {
    /// 不经 `AppCtx` 直接持有 service 的独立 assembly 用它提交，builder 与 `ctx.submit` 相同。
    pub fn submit<T: TaskSpec>(&self, task: T) -> crate::Submit<'static, T> {
        crate::Submit::new(Some(Arc::new(self.clone())), task)
    }

    /// 本进程不是 coordinator 时向其余成员问一轮，业务因此在任何进程上都用同
    /// 一个 `lookup_task` 拿到可用的 `TaskHandle`，而不是只能在接纳进程上读结果。
    pub async fn lookup_task<T: TaskSpec>(
        &self,
        id: impl crate::IntoTaskId,
    ) -> Result<TaskHandle<T>, TaskLookupError> {
        let id = id.into_task_id().map_err(TaskLookupError::InvalidId)?;
        if let Some(durable) = self.inner.durable.get() {
            return self.lookup_stored::<T>(durable, id).await;
        }
        let Some(entry) = self.inner.runtime.get(id) else {
            return self.lookup_remote::<T>(id).await;
        };
        if entry.kind != T::KEY || entry.type_id != TypeId::of::<T>() {
            return Err(TaskLookupError::TypeMismatch {
                expected_kind: T::KEY,
                actual_kind: entry.kind,
            });
        }
        if entry.name != T::NAME || entry.version != T::VERSION {
            return Err(TaskLookupError::SchemaMismatch {
                expected_name: T::NAME,
                actual_name: entry.name.to_owned(),
            });
        }
        Ok(self.make_handle(entry))
    }

    pub(super) fn make_handle<T: TaskSpec>(&self, entry: Arc<Entry>) -> TaskHandle<T> {
        let id = entry.id;
        let control: Arc<dyn TaskControl<T>> = Arc::new(LocalControl::<T> {
            owner: self.inner.clone(),
            entry,
            marker: PhantomData,
        });
        TaskHandle::new(id, control)
    }
}
