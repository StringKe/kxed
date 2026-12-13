//! 按需拆分的浏览器端功能脚本包：由对应 SDUI/Fly 组件在渲染期通过 `RenderSink` 声明，
//! 首屏直接随 `<head>` `<script defer>` 与 `runtime.js` 并行下载（零额外往返），SPA 切页时由 `KxedAssetRegistry` 按需加载并去重。

use crate::asset::Script;
use crate::sdui::render::push_script;
use crate::RenderSink;

pub const SDUI_COMPONENTS_SCRIPT: Script =
    crate::script!(file: "assets/kxed-sdui-components.js").before_alpine();
pub const FORM_WIDGETS_SCRIPT: Script = crate::script!(file: "assets/kxed-form-widgets.js");
pub const TABLE_GRID_SCRIPT: Script = crate::script!(file: "assets/kxed-table-grid.js");
pub const PASSKEY_SCRIPT: Script = crate::script!(file: "assets/kxed-passkey.js");
pub const UPLOAD_SCRIPT: Script = crate::script!(file: "assets/kxed-upload.js");
pub const UI_EXTRAS_SCRIPT: Script = crate::script!(file: "assets/kxed-ui-extras.js");
pub const CLIENTS_SCRIPT: Script = crate::script!(file: "assets/kxed-clients.js");

pub fn push_sdui_components(sink: &mut RenderSink<'_>) {
    push_script(sink, SDUI_COMPONENTS_SCRIPT);
}

pub fn push_form_widgets(sink: &mut RenderSink<'_>) {
    push_script(sink, FORM_WIDGETS_SCRIPT);
}

pub fn push_table_grid(sink: &mut RenderSink<'_>) {
    push_script(sink, TABLE_GRID_SCRIPT);
}

pub fn push_passkey(sink: &mut RenderSink<'_>) {
    push_script(sink, PASSKEY_SCRIPT);
}

pub fn push_upload(sink: &mut RenderSink<'_>) {
    push_script(sink, UPLOAD_SCRIPT);
}

pub fn push_ui_extras(sink: &mut RenderSink<'_>) {
    push_script(sink, UI_EXTRAS_SCRIPT);
}

pub fn push_clients(sink: &mut RenderSink<'_>) {
    push_script(sink, CLIENTS_SCRIPT);
}
