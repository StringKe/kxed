use super::App;
use kxed_runtime::task::TaskMiddleware;
use std::sync::Arc;

impl App {
    /// 登记一个包住每次 Normal Task attempt 的中间件；先登记的在外层，按登记顺序执行。
    /// 中间件在发起这次 attempt 的进程里运行，返回 `Err` 时按它的 `CallFailure` 分类计入本次 attempt。
    pub fn task_middleware(mut self, middleware: impl TaskMiddleware) -> Self {
        self.task_middleware.push(Arc::new(middleware));
        self
    }
}
