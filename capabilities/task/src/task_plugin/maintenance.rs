use super::TaskPlugin;
use crate::TaskService;

/// 相对工作目录，与缺省 Task 存储文件 `kxed-tasks.sqlite` 在同一处。
const MAINTENANCE_FILE: &str = "kxed-maintenance";

impl TaskPlugin {
    /// 没有打开 Task 存储时，`down` 与 `up` 写工作目录下的 `kxed-maintenance` 文件，服务进程每个轮询间隔读它；
    /// 打开了存储时维护状态照旧存在共享控制行里。默认 assembly 在 Task 存储不是内存 SQLite 时打开它。
    pub fn with_local_maintenance(mut self) -> Self {
        self.local_maintenance = true;
        self
    }

    pub(super) fn attach_local_maintenance(&self, service: &TaskService) {
        if self.local_maintenance && !self.durable() {
            service.attach_maintenance_file(MAINTENANCE_FILE.into());
        }
    }
}
