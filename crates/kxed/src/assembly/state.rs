use crate::runtime::Runtime;
use std::sync::Arc;

pub(crate) struct RuntimeViewState {
    pub(crate) runtime: Arc<Runtime>,
    /// 本进程是运维命令的进程，启动时判定一次：出站投递与 `#[dispatch]` 每次调用只读这个字段。
    pub(crate) command_process: bool,
}

#[cfg(test)]
impl RuntimeViewState {
    /// 服务进程的视图。
    pub(crate) fn serving(runtime: Arc<Runtime>) -> Self {
        Self {
            runtime,
            command_process: false,
        }
    }
}
