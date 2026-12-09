//! 跨进程 trace 上下文。capability 只依赖 kxed-core，W3C/OTel 的转换由 facade 在启用 telemetry 时通过 [`install`] 注入；未安装时 [`current`] 与 [`instrument`] 返回 `None`，调用方不传播也不建 span。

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
    pub fn to_bytes(self) -> [u8; TRACE_CONTEXT_LEN] {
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

    /// 编码为 W3C Trace Context v00 `traceparent` 头值：`00-<32 hex>-<16 hex>-<2 hex>`。
    pub fn to_traceparent(self) -> String {
        let mut out = String::with_capacity(55);
        out.push_str("00-");
        push_hex(&mut out, &self.trace_id);
        out.push('-');
        push_hex(&mut out, &self.span_id);
        out.push('-');
        push_hex(&mut out, &[self.flags]);
        out
    }

    /// 按 W3C Trace Context v00 严格解析 `traceparent` 头值；全零 `trace_id`/`span_id` 或含大写字母均视为无效。
    pub fn from_traceparent(value: &str) -> Option<Self> {
        let value = value.trim();
        let mut parts = value.split('-');
        let (version, trace, span, flags) =
            (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some()
            || version != "00"
            || trace.len() != 32
            || span.len() != 16
            || flags.len() != 2
        {
            return None;
        }
        let mut trace_id = [0_u8; 16];
        let mut span_id = [0_u8; 8];
        let mut flag_bytes = [0_u8; 1];
        decode_lower_hex(trace, &mut trace_id)?;
        decode_lower_hex(span, &mut span_id)?;
        decode_lower_hex(flags, &mut flag_bytes)?;
        if trace_id == [0; 16] || span_id == [0; 8] {
            return None;
        }
        Some(Self {
            trace_id,
            span_id,
            flags: flag_bytes[0],
        })
    }
}

fn push_hex(out: &mut String, bytes: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
}

fn decode_lower_hex(input: &str, out: &mut [u8]) -> Option<()> {
    let (pairs, remainder) = input.as_bytes().as_chunks::<2>();
    if !remainder.is_empty() || pairs.len() != out.len() {
        return None;
    }
    for (slot, &[hi, lo]) in out.iter_mut().zip(pairs) {
        let hi = hex_nibble(hi)?;
        let lo = hex_nibble(lo)?;
        *slot = (hi << 4) | lo;
    }
    Some(())
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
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

    #[test]
    fn traceparent_round_trips_and_rejects_invalid_headers() {
        let header = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
        let parsed = TraceContext::from_traceparent(header).unwrap();
        assert_eq!(parsed.to_traceparent(), header);
        for invalid in [
            "ff-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
            "00-4BF92F3577B34DA6A3CE929D0E0E4736-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7",
        ] {
            assert_eq!(TraceContext::from_traceparent(invalid), None, "{invalid}");
        }
    }
}
