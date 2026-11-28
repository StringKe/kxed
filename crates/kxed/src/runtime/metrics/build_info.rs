use super::{metric_label, write_family};
use std::fmt::Write as _;

pub(crate) const KXED_VERSION: &str = env!("CARGO_PKG_VERSION");
pub(crate) const UNKNOWN_VERSION: &str = "unknown";
/// `App::version` 的长度上限，超过时启动失败：label 值进每次抓取，不能由应用无限放大。
pub(crate) const MAX_APP_VERSION_BYTES: usize = 64;

/// 镜像构建时由 `KXED_BUILD_REVISION` 写入 VCS 修订号，本地构建为 `unknown`。
pub(crate) fn build_revision() -> &'static str {
    option_env!("KXED_BUILD_REVISION")
        .filter(|revision| !revision.is_empty())
        .unwrap_or(UNKNOWN_VERSION)
}

/// `abort` 下任何 handler panic 都会结束整个进程，告警按这个 label 找出这样构建的副本。
pub(crate) const PANIC_STRATEGY: &str = if cfg!(panic = "abort") {
    "abort"
} else {
    "unwind"
};

pub(crate) fn render(output: &mut String, app_version: &str) {
    write_family(
        output,
        "kxed_build_info",
        "gauge",
        "Constant 1 labelled with the kxed, application and Fabric HELLO versions and the panic strategy of this process.",
    );
    let _ = writeln!(
        output,
        "kxed_build_info{{kxed_version=\"{}\",app_version=\"{}\",hello_version=\"{}\",revision=\"{}\",panic_strategy=\"{PANIC_STRATEGY}\"}} 1",
        metric_label(KXED_VERSION),
        metric_label(app_version),
        kxed_runtime::fabric::HELLO_VERSION,
        metric_label(build_revision()),
    );
}
