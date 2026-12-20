//! 按需拆分的浏览器端功能脚本包：由对应 SDUI/Fly 组件在渲染期通过 `RenderSink` 声明，
//! 首屏直接随 `<head>` `<script defer>` 与 `runtime.js` 并行下载（零额外往返），SPA 切页时由 `KxedAssetRegistry` 按需加载并去重。

use crate::asset::Script;
use crate::sdui::render::script_asset;
use crate::{RenderSink, ViewAsset};
use std::sync::LazyLock;

pub const SDUI_COMPONENTS_SCRIPT: Script =
    crate::script!(file: "assets/kxed-sdui-components.js").before_alpine();
pub const FORM_WIDGETS_SCRIPT: Script =
    crate::script!(file: "assets/kxed-form-widgets.js").before_alpine();
pub const RICHTEXT_SCRIPT: Script = crate::script!(file: "assets/kxed-richtext.js").before_alpine();
pub const TABLE_GRID_SCRIPT: Script = crate::script!(file: "assets/kxed-table-grid.js");
pub const PASSKEY_SCRIPT: Script = crate::script!(file: "assets/kxed-passkey.js");
pub use crate::asset::{CLIENTS_SCRIPT, UPLOAD_SCRIPT};
pub const UI_EXTRAS_SCRIPT: Script = crate::script!(file: "assets/kxed-ui-extras.js");

macro_rules! bundle {
    ($push:ident, $script:ident) => {
        pub fn $push(sink: &mut RenderSink<'_>) {
            static ENTRY: LazyLock<(String, ViewAsset)> = LazyLock::new(|| {
                let asset = script_asset($script);
                (asset.dedup_key(), asset)
            });
            let (key, asset) = &*ENTRY;
            if !sink.assets.contains_key(key) {
                sink.push_asset(asset.clone());
            }
        }
    };
}

bundle!(push_sdui_components, SDUI_COMPONENTS_SCRIPT);
bundle!(push_form_widgets, FORM_WIDGETS_SCRIPT);
bundle!(push_richtext, RICHTEXT_SCRIPT);
bundle!(push_table_grid, TABLE_GRID_SCRIPT);
bundle!(push_passkey, PASSKEY_SCRIPT);
bundle!(push_upload, UPLOAD_SCRIPT);
bundle!(push_ui_extras, UI_EXTRAS_SCRIPT);
bundle!(push_clients, CLIENTS_SCRIPT);
