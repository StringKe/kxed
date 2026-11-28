//! handler 生命周期的本机事件。被隔离的进程连不上数据源，只能经控制管道交出这份记录；
//! docker 放置的全部容器共用一个内核时钟，ssh 放置由启动器先实测各主机与控制器的偏差，墙钟时刻才可以直接比较先后。

use kxed::prelude::{Deserialize, Serialize};
use kxed::task::TaskId;
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Started,
    SideEffect,
    Committed,
    Returned,
    Revoked,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Event {
    pub task: String,
    pub attempt: u32,
    pub kind: Kind,
    pub at_micros: u64,
}

static LOG: Mutex<Vec<Event>> = Mutex::new(Vec::new());

pub fn snapshot() -> Vec<Event> {
    LOG.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// 一次 handler 执行：没走到 `returned` 就被丢弃的 future 记为 `Revoked`，时刻就是框架撤销它的时刻。
pub struct Watch {
    task: String,
    attempt: u32,
    returned: bool,
}

impl Watch {
    pub fn start(task: TaskId, attempt: u32) -> Self {
        let watch = Self {
            task: task.to_string(),
            attempt,
            returned: false,
        };
        watch.record(Kind::Started);
        watch
    }

    pub fn record(&self, kind: Kind) {
        let event = Event {
            task: self.task.clone(),
            attempt: self.attempt,
            kind,
            at_micros: now_micros(),
        };
        LOG.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
    }

    pub fn returned(mut self) {
        self.record(Kind::Returned);
        self.returned = true;
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if !self.returned {
            self.record(Kind::Revoked);
        }
    }
}

pub fn now_micros() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("host clock after Unix epoch")
        .as_micros() as u64
}
