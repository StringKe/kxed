//! 内置管理页面共用的线性图标，统一委托 `sdui::icons` 的 Lucide 24×24 图标包。

use crate::sdui::{icons, Html};

pub(crate) fn users() -> Html {
    icons::users()
}

pub(crate) fn members() -> Html {
    icons::user()
}

pub(crate) fn queues() -> Html {
    icons::layers()
}

pub(crate) fn dead_letters() -> Html {
    icons::alert_triangle()
}

pub(crate) fn requests() -> Html {
    icons::activity()
}

pub(crate) fn audit_log() -> Html {
    icons::clipboard_list()
}

pub(crate) fn key() -> Html {
    icons::key()
}

pub(crate) fn tenants() -> Html {
    icons::building()
}
