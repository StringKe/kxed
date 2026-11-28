use super::TaskPlugin;
use crate::task::TaskMiddleware;
use std::sync::Arc;

impl TaskPlugin {
    /// facade 的 `App::task_middleware` 经它按登记顺序追加；排在前面的包在外层。
    #[doc(hidden)]
    pub fn with_middleware(mut self, middleware: Arc<dyn TaskMiddleware>) -> Self {
        self.middleware.push(middleware);
        self
    }
}
