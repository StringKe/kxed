use crate::handler::AfterWork;
use crate::http::HeaderValue;
use parking_lot::Mutex;

type SetCookieSource = Box<dyn Fn() -> Option<HeaderValue> + Send + Sync>;

pub(crate) const MAX_AFTER_RESPONSE: usize = 16;

/// 响应后任务队列与期限层的 `Set-Cookie` 槽随 `RequestContext` 同一次分配：多数请求两者都不登记，单独的 `Arc` 与请求扩展项每个请求都要付一次。
pub(super) struct Deferred {
    set_cookie: Mutex<Option<SetCookieSource>>,
    after: Mutex<AfterQueue>,
}

enum AfterQueue {
    /// 不是业务 HTTP 请求的 context，登记没有人会执行。
    Unsupported,
    Open(Vec<AfterWork>),
    /// 响应已产生，host 取走了任务。
    Taken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AfterRefusal {
    Unsupported,
    Produced,
    Full,
}

impl Deferred {
    pub(super) fn new(after_response: bool) -> Self {
        Self {
            set_cookie: Mutex::new(None),
            after: Mutex::new(if after_response {
                AfterQueue::Open(Vec::new())
            } else {
                AfterQueue::Unsupported
            }),
        }
    }

    pub(super) fn register_set_cookie(
        &self,
        source: impl Fn() -> Option<HeaderValue> + Send + Sync + 'static,
    ) {
        *self.set_cookie.lock() = Some(Box::new(source));
    }

    pub(super) fn take_set_cookie(&self) -> Option<HeaderValue> {
        let source = self.set_cookie.lock().take()?;
        source()
    }

    pub(super) fn push_after(&self, work: AfterWork) -> Result<(), AfterRefusal> {
        match &mut *self.after.lock() {
            AfterQueue::Unsupported => Err(AfterRefusal::Unsupported),
            AfterQueue::Taken => Err(AfterRefusal::Produced),
            AfterQueue::Open(queue) if queue.len() >= MAX_AFTER_RESPONSE => Err(AfterRefusal::Full),
            AfterQueue::Open(queue) => {
                queue.push(work);
                Ok(())
            }
        }
    }

    pub(super) fn take_after(&self) -> Vec<AfterWork> {
        let mut after = self.after.lock();
        match &mut *after {
            AfterQueue::Unsupported | AfterQueue::Taken => Vec::new(),
            AfterQueue::Open(queue) => {
                let work = std::mem::take(queue);
                *after = AfterQueue::Taken;
                work
            }
        }
    }
}
