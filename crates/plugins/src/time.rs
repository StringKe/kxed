//! 插件共享的 Unix 时间戳与时长毫秒换算工具。

use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[allow(dead_code)]
pub(crate) fn duration_ms_i64(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

#[allow(dead_code)]
pub(crate) fn now_unix_ms_i64() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, duration_ms_i64)
}

#[allow(dead_code)]
pub(crate) fn now_unix_ms_u64() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

#[allow(dead_code)]
pub(crate) fn now_unix_secs_u64() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[allow(dead_code)]
pub(crate) fn clock_unix_ms_i64() -> i64 {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(i64::MAX)
}
