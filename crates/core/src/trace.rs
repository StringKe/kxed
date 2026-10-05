//! 跨进程 trace 上下文。capability 只依赖 kxed-core，W3C/OTel 的转换由 facade 在启用 telemetry 时
//! 通过 [`install`] 注入；未安装时 [`current`] 与 [`instrument`] 返回 `None`，调用方不传播也不建 span。

use std::sync::OnceLock;

/// wire 上的字节长度：16 字节 trace id、8 字节 span id、1 字节 flags，与 Fabric envelope 的 trace 字段一致。
pub const TRACE_CONTEXT_LEN: usize = 25;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TraceContext {
    pub trace_id: [u8; 16],
    pub span_id: [u8; 8],
    pub flags: u8,
}

impl TraceContext {
    pub fn to_bytes(&self) -> [u8; TRACE_CONTEXT_LEN] {
        let mut bytes = [0_u8; TRACE_CONTEXT_LEN];
        bytes[..16].copy_from_slice(&self.trace_id);
        bytes[16..24].copy_from_slice(&self.span_id);
        bytes[24] = self.flags;
        bytes
    }

    pub fn from_bytes(bytes: &[u8; TRACE_CONTEXT_LEN]) -> Self {
        let mut trace_id = [0_u8; 16];
        let mut span_id = [0_u8; 8];
        trace_id.copy_from_slice(&bytes[..16]);
        span_id.copy_from_slice(&bytes[16..24]);
        Self {
            trace_id,
            span_id,
            flags: bytes[24],
        }
    }
}

/// 当前执行点的 trace 上下文来源。
pub type CurrentHook = fn() -> Option<TraceContext>;
/// 以远端上下文为父建立接收侧 span。
pub type InstrumentHook = fn(&TraceContext, &'static str) -> tracing::Span;

static CURRENT: OnceLock<CurrentHook> = OnceLock::new();
static INSTRUMENT: OnceLock<InstrumentHook> = OnceLock::new();

/// 进程内只生效第一次安装；返回值表示本次是否生效。
#[doc(hidden)]
pub fn install(current: CurrentHook, instrument: InstrumentHook) -> bool {
    let first = CURRENT.set(current).is_ok();
    let _ = INSTRUMENT.set(instrument);
    first
}

pub fn current() -> Option<TraceContext> {
    CURRENT.get().and_then(|hook| hook())
}

pub fn instrument(context: &TraceContext, name: &'static str) -> Option<tracing::Span> {
    INSTRUMENT.get().map(|hook| hook(context, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_round_trip_in_wire_order() {
        let context = TraceContext {
            trace_id: [7; 16],
            span_id: [9; 8],
            flags: 1,
        };
        let bytes = context.to_bytes();
        assert_eq!(&bytes[..16], &[7; 16]);
        assert_eq!(&bytes[16..24], &[9; 8]);
        assert_eq!(bytes[24], 1);
        assert_eq!(TraceContext::from_bytes(&bytes), context);
    }

    #[test]
    fn hooks_report_none_until_installed() {
        assert!(current().is_none());
        let context = TraceContext {
            trace_id: [1; 16],
            span_id: [2; 8],
            flags: 0,
        };
        assert!(instrument(&context, "test").is_none());
    }
}
