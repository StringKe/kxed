use crate::templates::{Rendered, Templates};
use kxed_core::{AppCtx, AppErr};
use serde::Serialize;

/// 从任何带 `AppCtx` 的上下文渲染模板；没有安装 `TemplatesPlugin` 时返回 500，code `state_not_registered`。
pub trait AppCtxTemplates {
    fn render_template<S: Serialize>(&self, name: &str, context: S) -> Result<Rendered, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxTemplates for C {
    #[track_caller]
    fn render_template<S: Serialize>(&self, name: &str, context: S) -> Result<Rendered, AppErr> {
        self.as_ref()
            .require_state::<Templates>()?
            .render(name, context)
    }
}
