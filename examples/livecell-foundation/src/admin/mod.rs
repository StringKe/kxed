use crate::action_positions::ActionPositions;
use crate::notes::Notes;
use crate::shipments::Shipments;
use kxed::plugins::livecell::fly::panel::LocaleSwitcher;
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
    shipments: Shipments,
) -> Result<(), MountError> {
    Panel::new("notes", "/", Arc::new(PublicDemoAccess))
        .brand(
            Brand::make("Notes")
                .logo_image(crate::brand::LOGO_MARK, "")
                .url("/notes"),
        )
        // 顶栏语言切换写 kxed_locale cookie；`config/i18n.toml` 声明 en 与 zh-CN 两种语言。
        .locale_switcher(LocaleSwitcher::new())
        .resource(notes)
        .resource(action_positions)
        .resource(shipments)
        .register(runtime)
}
