//! 沙箱内无人处理的 Promise rejection：只记日志，不改变渲染结果。
//! QuickJS 先对无处理器的被拒 promise 报 `is_handled = false`，事后挂上处理器再报 `true`（并行发起、逐个 await 的常见写法）。
//! 因此按 promise 配对，渲染结束仍未处理的才写 warn；配对靠 promise 上的注册表 Symbol 编号，不持有 JS 值。

use parking_lot::Mutex;
use rquickjs::{Coerced, Ctx, Function, Object, Symbol, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

const MARK: &str = "kxed.ssr.unhandledRejection";
/// 单次渲染最多暂存的未处理 rejection 条数，超出只计数，防止失控脚本撑大内存与日志。
const MAX_PENDING: usize = 32;

#[derive(Default)]
struct Pending {
    next_id: u32,
    entries: BTreeMap<u32, Rejection>,
    dropped: usize,
}

struct Rejection {
    message: String,
    stack: Option<String>,
}

/// 单次渲染的 rejection 记录器：`tracker` 装进运行时，渲染结束后 `report` 写日志。
#[derive(Clone, Default)]
pub(crate) struct RejectionLog {
    pending: Arc<Mutex<Pending>>,
}

impl RejectionLog {
    pub(crate) fn tracker(&self) -> rquickjs::runtime::RejectionTracker {
        let pending = Arc::clone(&self.pending);
        Box::new(move |ctx, promise, reason, is_handled| {
            // 先做完 JS 侧读写再加锁，持锁期间不回到脚本。
            let marked = mark_symbol(&ctx).ok().zip(promise.into_object());
            if is_handled {
                let id =
                    marked.and_then(|(mark, obj)| obj.get::<_, Option<u32>>(mark).ok().flatten());
                if let Some(id) = id {
                    pending.lock().entries.remove(&id);
                }
                return;
            }
            let rejection = describe(&reason);
            let mut pending = pending.lock();
            if pending.entries.len() >= MAX_PENDING {
                pending.dropped += 1;
                return;
            }
            let id = pending.next_id;
            pending.next_id = pending.next_id.wrapping_add(1);
            pending.entries.insert(id, rejection);
            drop(pending);
            if let Some((mark, obj)) = marked {
                // 冻结的 promise 挂不上编号，就无法与之后的 handled 配对，照样按未处理记下。
                let _ = obj.set(mark, id);
            }
        })
    }

    pub(crate) fn report(&self, request_id: &str) {
        let pending = std::mem::take(&mut *self.pending.lock());
        for rejection in pending.entries.into_values() {
            tracing::warn!(
                target: "kxed::web_ssr",
                request_id,
                error = %rejection.message,
                stack = rejection.stack.as_deref().unwrap_or(""),
                "unhandled promise rejection in SSR sandbox"
            );
        }
        if pending.dropped > 0 {
            tracing::warn!(
                target: "kxed::web_ssr",
                request_id,
                dropped = pending.dropped,
                "more unhandled promise rejections in SSR sandbox were not recorded"
            );
        }
    }
}

fn mark_symbol<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Symbol<'js>> {
    let symbol: Object<'js> = ctx.globals().get("Symbol")?;
    let registry_for: Function<'js> = symbol.get("for")?;
    registry_for.call((MARK,))
}

fn describe(reason: &Value<'_>) -> Rejection {
    if let Some(obj) = reason.as_object() {
        let message = obj
            .get::<_, Option<Coerced<String>>>("message")
            .ok()
            .flatten();
        if let Some(message) = message {
            let stack = obj.get::<_, Option<String>>("stack").ok().flatten();
            return Rejection {
                message: message.0,
                stack,
            };
        }
    }
    let message = reason
        .get::<Coerced<String>>()
        .map(|text| text.0)
        .unwrap_or_else(|_| format!("<{}>", reason.type_name()));
    Rejection {
        message,
        stack: None,
    }
}
