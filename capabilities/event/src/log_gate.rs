//! 远端坏帧、版本不匹配、subscriber 解码拒绝与被跳过的 durable 订阅的 warn 闸门：同一 identity 的同一类每个窗口只放行一条，
//! 被压下的条数在下一次放行时带出，精确计数仍由 metrics 承担。

use parking_lot::Mutex;
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::Instant;

const WINDOW: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RejectLog {
    Frame,
    Version,
    Decode,
    Failed,
    DurableSkipped,
}

impl RejectLog {
    const fn index(self) -> usize {
        match self {
            Self::Frame => 0,
            Self::Version => 1,
            Self::Decode => 2,
            Self::Failed => 3,
            Self::DurableSkipped => 4,
        }
    }
}

#[derive(Default)]
struct Entry {
    last: Option<Instant>,
    suppressed: u64,
}

type Windows = [Mutex<Entry>; 5];

/// 窗口只按本机注册的 identity 预建；远端帧可带任意 identity，未注册的全部共用一组窗口，key 数不随对端增长。
#[derive(Default)]
pub(crate) struct RejectLogGate {
    registered: HashMap<&'static str, Windows>,
    unregistered: Windows,
}

impl RejectLogGate {
    pub(crate) fn with_identities(identities: &[&'static str]) -> Self {
        Self {
            registered: identities
                .iter()
                .map(|identity| (*identity, Windows::default()))
                .collect(),
            unregistered: Windows::default(),
        }
    }

    /// 放行时返回自上次放行以来被压下的条数；`None` 表示本条应被压下。
    pub(crate) fn admit(&self, identity: &str, kind: RejectLog, now: Instant) -> Option<u64> {
        let windows = self.registered.get(identity).unwrap_or(&self.unregistered);
        let mut entry = windows[kind.index()].lock();
        if entry
            .last
            .is_some_and(|last| now.saturating_duration_since(last) < WINDOW)
        {
            entry.suppressed += 1;
            return None;
        }
        entry.last = Some(now);
        Some(std::mem::take(&mut entry.suppressed))
    }
}
