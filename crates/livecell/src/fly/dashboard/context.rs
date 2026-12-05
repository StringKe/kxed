use std::any::Any;
use std::sync::Arc;

/// 仪表盘整页共享的只读取数上下文：每轮加载只执行一次并经 `Arc` 扇出给同页全部卡片。
#[derive(Clone, Default)]
pub struct DashboardLoadCtx {
    value: Option<Arc<dyn Any + Send + Sync>>,
}

impl DashboardLoadCtx {
    pub fn empty() -> Self {
        Self { value: None }
    }

    pub fn new<T: Send + Sync + 'static>(value: T) -> Self {
        Self {
            value: Some(Arc::new(value)),
        }
    }

    pub fn get<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.value
            .as_deref()
            .and_then(|value| value.downcast_ref::<T>())
    }

    pub fn is_empty(&self) -> bool {
        self.value.is_none()
    }
}

impl std::fmt::Debug for DashboardLoadCtx {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DashboardLoadCtx")
            .field("present", &self.value.is_some())
            .finish()
    }
}
