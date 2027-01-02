//! 确认弹窗：一个 action 的第二步。表单字段写在独立的 `$modal:<key>` 命名空间下，两个 modal 用同名字段不会共用一份状态；开合写在 `modal_open_field` 下，关着时只渲染遮罩外壳，打开后由那次 store 写入触发的重绘取回面板。

mod preview;
pub(super) mod render;
#[cfg(test)]
mod render_tests;
pub(super) mod slide_over;
#[cfg(test)]
pub(crate) mod testing;

use crate::sdui::actions::chrome::ActionChrome;
use crate::sdui::schema::{
    Closure, ClosureCtx, Color, IntoClosure, IntoSchema, IntoSchemaSlot, Schema, SchemaSlot,
    SchemaSource, field_api::component_asset_builders,
};
use crate::sdui::table::escape_segment;
use crate::sdui::{Assets, DrawerPlacement, OverlaySize, PreEscaped, RenderSink};

/// modal 表单在 field store 里的顶层命名空间。它与页面字段分处不同顶层键，modal 内的 `reason` 因此不会覆盖页面上的 `reason`。
pub const MODAL_FIELD_ROOT: &str = "$modal";

/// 一个 modal 的 field path 前缀，形如 `$modal:deleteUser`。整体是单个路径段，数字 key 因此不会被 store 当成数组下标而按下标扩容。
pub fn modal_scope(key: &str) -> String {
    format!("{MODAL_FIELD_ROOT}:{}", escape_segment(key))
}

/// modal 内某个字段的完整 field path，handler 用它从 store 读这次提交的输入。
pub fn modal_field(key: &str, field: &str) -> String {
    format!("{}.{}", modal_scope(key), field)
}

/// 一个 modal 开合状态的 field path。开合写进 store 而不是只留在 Alpine 里，服务端才能只在打开时渲染面板（关着的弹窗不挂载内容），重挂后照样打开。
/// 测试里先打开再断言面板：`page.set(format!("field:{}", modal_open_field("$resource.action.rename:2")), true)`。
pub fn modal_open_field(key: &str) -> String {
    format!(
        "{}modal:{}",
        crate::store::UI_STATE_PREFIX,
        escape_segment(key)
    )
}

/// 本 modal 此刻是否打开，以页面 store 为准。
pub(crate) fn is_open(ctx: &ClosureCtx<'_>, key: &str) -> bool {
    crate::sdui::value::boolean_state(ctx.for_page_scope("").get(&modal_open_field(key)))
        .unwrap_or(false)
}

/// 触发按钮的点击表达式：打开对话框（面板取回前显示加载圈）并把焦点移到第一个输入或按钮（标题栏关闭键除外），键盘用户不会停在被遮住的页面上。
pub(crate) const OPEN_EXPRESSION: &str = "show('entry')";

/// 关闭表达式：收起对话框并把焦点还给触发按钮。
pub(crate) const CLOSE_EXPRESSION: &str = "dismiss()";

#[derive(Clone)]
pub struct Modal {
    heading: Option<Closure<String>>,
    form: bool,
    description: Option<Closure<String>>,
    icon: Option<Closure<PreEscaped<String>>>,
    schema: SchemaSource,
    footer: Option<SchemaSlot>,
    submit_label: Closure<String>,
    cancel_label: Closure<String>,
    close_label: Closure<String>,
    color: Option<Closure<Color>>,
    close_on_escape: Closure<bool>,
    close_on_backdrop_click: Option<Closure<bool>>,
    closable: Closure<bool>,
    size: Closure<OverlaySize>,
    slide_over: Closure<bool>,
    slide_over_placement: DrawerPlacement,
    fill_from_record: bool,
    preview: bool,
    preview_submit_label: Option<Closure<String>>,
    preview_confirm_label: Option<Closure<String>>,
    local_choices: bool,
    assets: Assets,
}

/// 没写标题时，纯确认框的标题是「执行这个操作？」，带 `schema` 的表单对话框取 action 的按钮文字。
impl Default for Modal {
    fn default() -> Self {
        Self {
            heading: None,
            form: false,
            description: None,
            icon: None,
            schema: Schema::new().into_schema(),
            footer: None,
            submit_label: crate::sdui::i18n::msg("sdui-confirm"),
            cancel_label: crate::sdui::i18n::msg("sdui-cancel"),
            close_label: crate::sdui::i18n::msg("sdui-close"),
            color: None,
            close_on_escape: Closure::value(true),
            close_on_backdrop_click: None,
            closable: Closure::value(true),
            size: Closure::value(OverlaySize::default()),
            slide_over: Closure::value(false),
            slide_over_placement: DrawerPlacement::End,
            fill_from_record: false,
            preview: false,
            preview_submit_label: None,
            preview_confirm_label: None,
            local_choices: false,
            assets: Assets::default(),
        }
    }
}

impl Modal {
    pub fn make(heading: impl IntoClosure<String>) -> Self {
        Self::default().heading(heading)
    }

    component_asset_builders!(assets);

    closure_builders! {
        heading(heading: String) => Some;
        description(description: String) => Some;
        /// 标题左侧的图标，通常配合 `color` 表达危险程度。
        icon(icon: PreEscaped<String>) => Some;
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self.form = true;
        self
    }

    /// 弹窗底部的附加内容槽（排在取消与提交按钮之前），接收文本、组件、Action 或其组合。
    pub fn footer<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.footer = Some(content.into_schema_slot());
        self
    }

    pub(crate) fn schema_source(&self) -> &SchemaSource {
        &self.schema
    }

    closure_builders! {
        submit_label(label: String);
        cancel_label(label: String);
        /// 关闭按钮的可访问名，默认 `Close`。
        close_label(label: String);
        /// 提交按钮的颜色，删除这类动作用 `Color::Danger`。未显式设置时继承触发按钮语义色（`Default` 退回 `Primary`）。
        color(color: Color) => Some;
    }

    pub(super) fn resolve_color(&self, ctx: &ClosureCtx<'_>, trigger_color: Color) -> Color {
        self.color
            .as_ref()
            .map_or(trigger_color, |color| color.get(ctx))
    }

    /// 按 Escape 不关闭对话框，默认关闭；与 `Drawer::without_close_on_escape` 同名同义。
    pub fn without_close_on_escape(self) -> Self {
        self.without_close_on_escape_if(true)
    }

    pub fn without_close_on_escape_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.close_on_escape = Closure::new(move |ctx| !off.get(ctx));
        self
    }

    /// 面板宽度，与 Drawer 共用一套阶梯，默认 `Md`。
    pub fn size(mut self, size: impl IntoClosure<OverlaySize>) -> Self {
        self.size = size.into_closure();
        self
    }

    /// 切换为侧滑抽屉渲染（复用 `Drawer`），支持宽/窄 `OverlaySize`。
    pub fn slide_over(self) -> Self {
        self.slide_over_if(true)
    }

    pub fn slide_over_if(mut self, slide_over: impl IntoClosure<bool>) -> Self {
        self.slide_over = slide_over.into_closure();
        self
    }

    /// 侧滑抽屉的滑出方向，默认 `DrawerPlacement::End`。
    pub fn slide_over_placement(mut self, placement: DrawerPlacement) -> Self {
        self.slide_over_placement = placement;
        self
    }

    /// 显式允许点击遮罩关闭弹窗，连已改动的表单也直接关闭。未声明时点遮罩即关闭，但表单已有未提交改动就拦截并抖动提示（侧滑抽屉形态仍默认不关含输入字段的表单）。
    pub fn close_on_backdrop_click(self) -> Self {
        self.close_on_backdrop_click_if(true)
    }

    pub fn close_on_backdrop_click_if(mut self, allow: impl IntoClosure<bool>) -> Self {
        self.close_on_backdrop_click = Some(allow.into_closure());
        self
    }

    /// 显式禁止点击遮罩关闭弹窗。
    pub fn without_close_on_backdrop_click(self) -> Self {
        self.close_on_backdrop_click_if(false)
    }

    pub fn without_close_on_backdrop_click_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.close_on_backdrop_click = Some(Closure::new(move |ctx| !off.get(ctx)));
        self
    }

    pub(crate) fn is_slide_over(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.slide_over.get(ctx)
    }

    pub(super) fn resolve_backdrop_close(&self, ctx: &ClosureCtx<'_>, body_html: &str) -> bool {
        match &self.close_on_backdrop_click {
            Some(explicit) => explicit.get(ctx),
            None => !(self.form && has_form_inputs(body_html)),
        }
    }

    /// 去掉右上角关闭按钮。取消按钮与 Escape 仍然可用。
    pub fn without_close_button(mut self) -> Self {
        self.closable = Closure::value(false);
        self
    }

    /// 表单打开时对尚未在 store 改写的字段自动回落到当前记录值。
    pub fn fill_from_record(mut self) -> Self {
        self.fill_from_record = true;
        self
    }

    /// 启用两步预览确认：第 1 步提交派发 `"{action}.preview"`，展示摘要后第 2 步派发 `action`。
    pub fn with_preview(mut self) -> Self {
        self.preview = true;
        self
    }

    /// 两步预览第 1 步的提交按钮文案。
    pub fn preview_submit_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.preview_submit_label = Some(label.into_closure());
        self
    }

    /// 两步预览第 2 步的确认执行按钮文案。
    pub fn preview_confirm_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.preview_confirm_label = Some(label.into_closure());
        self
    }

    /// 弹窗表单由框架持有、没有服务端变化回调时开启：没有联动的选择类字段只在浏览器里改值，提交时一并送达。
    #[cfg(feature = "fly")]
    pub(crate) const fn with_local_choices(mut self) -> Self {
        self.local_choices = true;
        self
    }

    pub(crate) const fn fills_from_record(&self) -> bool {
        self.fill_from_record
    }

    pub(super) fn form_ctx<'a>(&self, ctx: &'a ClosureCtx<'a>, scope: &'a str) -> ClosureCtx<'a> {
        let mut form = ctx
            .for_page_scope(scope)
            .with_local_choices(self.local_choices);
        if self.fill_from_record {
            if form.record().is_none()
                && let Some(rec) = ctx.row_record()
            {
                form = form.with_record(rec);
            }
            form = form.with_record_fallback();
        }
        form
    }

    /// 包住触发键与弹窗的 Alpine 组件：开合状态（同步到 store）、聚焦面板、焦点陷阱与把焦点还给触发按钮。
    pub(crate) fn scope_state(&self, ctx: &ClosureCtx<'_>, key: &str) -> String {
        let options = serde_json::json!({
            "trigger": crate::sdui::actions::keybinding::TRIGGER_REF,
            "path": modal_open_field(key),
            "open": is_open(ctx, key),
        });
        format!("kxedDisclosure({options})")
    }

    fn resolve_heading(&self, ctx: &ClosureCtx<'_>, label: &str) -> String {
        match &self.heading {
            Some(heading) => heading.get(ctx),
            None if self.form => label.to_owned(),
            None => ctx.sdui("sdui-modal-heading"),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_with_context(
        &self,
        ctx: &ClosureCtx<'_>,
        trigger_color: Color,
        key: &str,
        action: &str,
        label: &str,
        arguments: Vec<serde_json::Value>,
        metadata: serde_json::Value,
        sink: &mut RenderSink<'_>,
    ) {
        crate::sdui::bundles::push_sdui_components(sink);
        crate::sdui::bundles::push_ui_extras(sink);
        let heading = self.resolve_heading(ctx, label);
        render::render(
            self,
            &ctx.without_position(),
            trigger_color,
            key,
            action,
            &heading,
            arguments,
            metadata,
            sink,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_slide_over_with_context(
        &self,
        ctx: &ClosureCtx<'_>,
        chrome: &ActionChrome,
        shortcut: Option<String>,
        hint: Option<String>,
        key: &str,
        action: &str,
        label: &str,
        arguments: Vec<serde_json::Value>,
        metadata: serde_json::Value,
        sink: &mut RenderSink<'_>,
    ) {
        crate::sdui::bundles::push_sdui_components(sink);
        let heading = self.resolve_heading(ctx, label);
        slide_over::render(
            self, ctx, chrome, shortcut, hint, key, action, &heading, arguments, metadata, sink,
        );
    }
}

fn has_form_inputs(html: &str) -> bool {
    html.contains("<input")
        || html.contains("<textarea")
        || html.contains("<select")
        || html.contains("contenteditable=\"true\"")
}
