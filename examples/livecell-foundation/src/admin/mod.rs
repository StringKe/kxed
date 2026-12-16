use crate::action_positions::ActionPositions;
use crate::notes::Notes;
use kxed::plugins::livecell::fly::{Panel, PanelAccess};
use kxed::plugins::livecell::sdui::{Brand, LivecellRuntime, MountError, Viewer};
use std::sync::Arc;

struct PublicDemoAccess;

impl PanelAccess for PublicDemoAccess {
    async fn allows(&self, _panel: &str, _viewer: &Viewer, _path: &str) -> Result<bool, String> {
        // 示例只管理公开的临时数据，生产应用须查询实际账户与租户权限。
        Ok(true)
    }
}

pub fn register(
    runtime: &LivecellRuntime,
    notes: Notes,
    action_positions: ActionPositions,
) -> Result<(), MountError> {
    Panel::new("notes", "/", Arc::new(PublicDemoAccess))
        .brand(
            Brand::make("Notes")
                .logo_image(crate::brand::LOGO_MARK, "")
                .url("/notes"),
        )
        .resource(notes)
        .resource(action_positions)
        .register(runtime)
}
