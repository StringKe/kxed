//! 进行中的调用登记：按 `(webview label, call_id)` 保存取消令牌与 256 帧未确认背压窗口。
//! 流结束即移除；页面刷新与关窗由 `cancel_webview` 一次取消该 webview 的全部在途调用。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

/// 每个流最多 256 帧未确认；消费侧每 32 帧发送一次确认。
pub const WINDOW: usize = 256;

/// 消费侧确认步长。
pub const ACK_EVERY: u32 = 32;

#[derive(Clone)]
pub struct Call {
    pub cancel: CancellationToken,
    pub window: Arc<Semaphore>,
}

#[derive(Default)]
pub struct Calls {
    open: Mutex<HashMap<(String, String), Call>>,
}

impl Calls {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), Call>> {
        self.open
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 同一 `call_id` 重复登记时先取消在途调用，防止页面复用 id 留下孤儿流。
    pub fn open(&self, label: &str, call_id: &str) -> Call {
        let call = Call {
            cancel: CancellationToken::new(),
            window: Arc::new(Semaphore::new(WINDOW)),
        };
        if let Some(previous) = self
            .lock()
            .insert((label.to_owned(), call_id.to_owned()), call.clone())
        {
            previous.cancel.cancel();
        }
        call
    }

    pub fn close(&self, label: &str, call_id: &str, call: &Call) {
        let mut open = self.lock();
        let key = (label.to_owned(), call_id.to_owned());
        if open
            .get(&key)
            .is_some_and(|current| Arc::ptr_eq(&current.window, &call.window))
        {
            open.remove(&key);
        }
    }

    pub fn cancel(&self, label: &str, call_id: &str) {
        if let Some(call) = self.lock().remove(&(label.to_owned(), call_id.to_owned())) {
            call.cancel.cancel();
        }
    }

    /// 确认数不超过已发出的帧数，窗口不会被多报的 ack 撑大。
    pub fn ack(&self, label: &str, call_id: &str, n: u32) {
        if let Some(call) = self.lock().get(&(label.to_owned(), call_id.to_owned())) {
            let room = WINDOW.saturating_sub(call.window.available_permits());
            call.window.add_permits((n as usize).min(room));
        }
    }

    pub fn cancel_webview(&self, label: &str) {
        self.lock().retain(|(owner, _), call| {
            let keep = owner != label;
            if !keep {
                call.cancel.cancel();
            }
            keep
        });
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
