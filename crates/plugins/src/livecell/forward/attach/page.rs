//! 代理连接当前所在的页面，以及命令与推送泵之间的先后。

use std::sync::Mutex;
use tokio::sync::{Mutex as AsyncMutex, MutexGuard};

/// 命令执行到切页完成期间持有 `command`，推送泵读页面前等它释放：与本机连接在同一个 `select!` 循环里先切页再取推送同序，导航途中为新页面发布的推送（如 `load_async` 结果）不会按切页前的页面丢弃。
pub(crate) struct CurrentPage {
    page: Mutex<String>,
    command: AsyncMutex<()>,
}

impl CurrentPage {
    pub(crate) fn new(page: String) -> Self {
        Self {
            page: Mutex::new(page),
            command: AsyncMutex::new(()),
        }
    }

    pub(crate) fn get(&self) -> String {
        self.page.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// 没有命令在执行时的页面。
    pub(crate) async fn settled(&self) -> String {
        let _command = self.command.lock().await;
        self.get()
    }

    pub(super) async fn begin_command(&self) -> MutexGuard<'_, ()> {
        self.command.lock().await
    }

    /// 页面变化时以切页前的页面调用 `switch`；`switch` 失败时页面保持原样。
    pub(super) fn switch_to<E>(
        &self,
        next: &str,
        switch: impl FnOnce(&str) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut page = self.page.lock().unwrap_or_else(|e| e.into_inner());
        if *page != next {
            switch(&page)?;
            *page = next.to_string();
        }
        Ok(())
    }
}
