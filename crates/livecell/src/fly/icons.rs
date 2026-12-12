//! 内置管理页面共用的线性图标，统一委托 `sdui::icons` 的 Lucide 24×24 图标包。

use crate::sdui::{icons, PreEscaped};

pub(crate) fn users() -> PreEscaped<String> {
    icons::users()
}

pub(crate) fn members() -> PreEscaped<String> {
    icons::user()
}

pub(crate) fn queues() -> PreEscaped<String> {
    icons::layers()
}

pub(crate) fn dead_letters() -> PreEscaped<String> {
    icons::alert_triangle()
}

pub(crate) fn requests() -> PreEscaped<String> {
    icons::activity()
}

pub(crate) fn audit_log() -> PreEscaped<String> {
    icons::clipboard_list()
}

pub(crate) fn key() -> PreEscaped<String> {
    icons::key()
}

pub(crate) fn tenants() -> PreEscaped<String> {
    icons::building()
}
