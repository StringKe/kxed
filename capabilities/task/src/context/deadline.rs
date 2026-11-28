use std::time::{Instant, SystemTime};

/// Task 的截止时刻经 `AppCtx::deadline()` 交给只依赖 kxed-core 的 plugin，出站调用据此约束剩余时间。
pub(crate) fn app_until(
    app: &kxed_core::AppCtx,
    deadline: Option<SystemTime>,
) -> kxed_core::AppCtx {
    let remaining = deadline.map(|deadline| {
        deadline
            .duration_since(SystemTime::now())
            .unwrap_or_default()
    });
    match remaining.and_then(|remaining| Instant::now().checked_add(remaining)) {
        Some(at) => app.clone().with_deadline(at),
        None => app.clone(),
    }
}
