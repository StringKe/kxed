use crate::notes::Notes;
use kxed::plugins::livecell::fly::{Panel, PanelAccess, PanelFuture};
use kxed::plugins::livecell::sdui::{Brand, LivecellRuntime, MountError, Viewer};
use std::sync::Arc;

struct PublicDemoAccess;

impl PanelAccess for PublicDemoAccess {
    fn allows<'a>(
        &'a self,
        _panel: &'a str,
        _viewer: &'a Viewer,
        _path: &'a str,
    ) -> PanelFuture<'a, bool> {
        // 示例只管理公开的临时数据，生产应用须查询实际账户与租户权限。
        Box::pin(async { Ok(true) })
    }
}

pub fn register(runtime: &LivecellRuntime, notes: Notes) -> Result<(), MountError> {
    Panel::new("notes", "/", Arc::new(PublicDemoAccess))
        .brand(Brand::make("Notes").url("/notes"))
        .resource(move || notes.clone())
        .register(runtime)
}
