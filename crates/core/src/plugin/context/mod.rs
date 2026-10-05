mod build;
mod gate;
mod run;
mod stop;

pub use build::PluginBuild;
pub use run::PluginRun;
pub(crate) use run::RunParts;
pub use stop::PluginStop;

use std::time::Duration;

/// fraction 来自下游常量，NaN 与越界值不能让 `Duration::mul_f32` panic 或放大预算。
pub(super) fn budget_slice(
    total: Duration,
    remaining: Duration,
    fraction: f32,
    floor: Duration,
) -> Duration {
    let fraction = if fraction.is_nan() {
        0.0
    } else {
        fraction.clamp(0.0, 1.0)
    };
    // fraction 已限定在 0..=1，浮点舍入仍可能越过 Duration::MAX；整数 total 是安全上界。
    let scaled =
        Duration::try_from_secs_f64(f64::from(fraction) * total.as_secs_f64()).unwrap_or(total);
    remaining.min(scaled.max(floor))
}

#[cfg(test)]
mod tests;
