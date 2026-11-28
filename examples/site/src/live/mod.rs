//! 官网进程里真实运行的后端能力：Task、Event、Cron、Resident、Presence 与类型化 RPC。
//! 声明都写在 `demos/backend_*.rs` 里，文档展示的就是这些源码；这里只放它们共用的状态与限额，限额数字见 `examples/site/README.md`。

mod connections;
mod limits;
mod state;

pub use connections::Connections;
#[cfg(test)]
pub use connections::MAX_OPEN_PER_IP;
pub use limits::{Budget, PageKey};
pub use state::{Beat, Board, Journal, Pulse, Steps, RUN_TTL};

use crate::library::Library;
use kxed::plugins::livecell::elements::{HtmlSpan, ToHtml};
use kxed::plugins::livecell::sdui::Html;
use kxed::plugins::livecell::LivecellAppCtx;
use std::ops::Deref;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub struct State {
    pub library: Arc<Library>,
    /// 统计任务每一步之间的停顿，让进度在页面上看得见；测试里缩到几毫秒。
    pub step: Duration,
    pub board: Board,
    pub journal: Journal,
    pub pulse: Pulse,
    pub connections: Connections,
    /// 每个页面实例每分钟、全站每分钟的名额。
    pub tasks: Budget,
    pub events: Budget,
    pub likes: Budget,
    pub searches: Budget,
    pages: AtomicU64,
    viewers: AtomicU64,
}

/// 经 `App::provide` 交给 handler、Task 与订阅者，克隆共享同一份状态。
#[derive(Clone)]
pub struct Live(Arc<State>);

impl Deref for Live {
    type Target = State;

    fn deref(&self) -> &State {
        &self.0
    }
}

impl Live {
    pub fn new(library: Arc<Library>) -> Self {
        Self::with_step(library, Duration::from_millis(600))
    }

    pub fn with_step(library: Arc<Library>, step: Duration) -> Self {
        Self(Arc::new(State {
            library,
            step,
            board: Board::default(),
            journal: Journal::default(),
            pulse: Pulse::default(),
            connections: Connections::default(),
            tasks: Budget::new(3, 30),
            events: Budget::new(6, 60),
            likes: Budget::new(10, 120),
            searches: Budget::new(30, 300),
            pages: AtomicU64::new(0),
            viewers: AtomicU64::new(0),
        }))
    }

    /// 给新建的页面实例一个编号，限额按它计。
    pub fn page(&self) -> PageKey {
        PageKey(self.pages.fetch_add(1, Ordering::Relaxed))
    }

    /// 给一条在线连接一个身份，同一个读者开两个标签页算两位。
    pub fn viewer(&self) -> u64 {
        self.viewers.fetch_add(1, Ordering::Relaxed)
    }
}

/// 演示组件拿到的两样东西：调用 kxed 能力的句柄，与共用的状态。
#[derive(Clone)]
pub struct Backend {
    pub app: LivecellAppCtx,
    pub live: Live,
}

/// 带实时内容的示例都放一个这样的标记，`assets/live.js` 看到它就让页面挂载，推送从打开页面起生效。
pub fn attach() -> Html {
    HtmlSpan::new()
        .data("site-attach", "")
        .attr("hidden", "")
        .to_html()
}
