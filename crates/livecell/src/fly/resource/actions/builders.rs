use super::ResourceAction;
use crate::fly::i18n;
use crate::sdui::schema::lookup;
use crate::sdui::{
    ActionChrome, Closure, ClosureCtx, Color, IntoClosure, IntoSchema, Modal, OverlayPlacement,
    OverlaySize, PageLanguage, Popconfirm, ToggleAction,
};
use serde_json::Value;

#[derive(Clone, Default)]
pub(crate) struct PopconfirmConfig {
    pub title: Option<Closure<String>>,
    pub description: Option<Closure<String>>,
    pub confirm_label: Option<Closure<String>>,
    pub cancel_label: Option<Closure<String>>,
    pub confirm_color: Option<Closure<Color>>,
    pub placement: Option<OverlayPlacement>,
}

impl PopconfirmConfig {
    pub(crate) fn resolved_title(&self, ctx: &ClosureCtx<'_>) -> String {
        match &self.title {
            Some(title) => title.get(ctx),
            None => ctx.sdui("sdui-popconfirm-title"),
        }
    }

    pub(crate) fn build(
        &self,
        method: String,
        chrome: ActionChrome,
        default_placement: OverlayPlacement,
    ) -> Popconfirm {
        let title = self
            .title
            .clone()
            .unwrap_or_else(|| Closure::new(|ctx| ctx.sdui("sdui-popconfirm-title")));
        let mut pop = Popconfirm::make(method)
            .title(title)
            .placement(self.placement.unwrap_or(default_placement));
        pop.chrome = chrome;
        if let Some(description) = &self.description {
            pop = pop.description(description.clone());
        }
        if let Some(label) = &self.confirm_label {
            pop = pop.confirm_label(label.clone());
        }
        if let Some(label) = &self.cancel_label {
            pop = pop.cancel_label(label.clone());
        }
        let action = pop.chrome.color.clone();
        let color = (self.confirm_color.clone())
            .unwrap_or_else(|| Closure::new(move |ctx| confirm_color_for(action.get(ctx))));
        pop.confirm_color(color)
    }
}

/// 没写 `confirm_color` 时确认键跟随动作颜色：警示类颜色照搬，其余用主色。
pub(crate) fn confirm_color_for(action: Color) -> Color {
    match action {
        Color::Warning | Color::Success | Color::Danger => action,
        _ => Color::Primary,
    }
}

impl ResourceAction {
    /// 行内或页头触发时原地弹出 Popconfirm，而不是整页跳转或打开 Modal。
    #[must_use]
    pub fn popconfirm(mut self, title: impl IntoClosure<String>) -> Self {
        self.popconfirm
            .get_or_insert_with(PopconfirmConfig::default)
            .title = Some(title.into_closure());
        self.custom_popconfirm = None;
        self
    }

    #[must_use]
    pub fn popconfirm_with(mut self, popconfirm: Popconfirm) -> Self {
        self.custom_popconfirm = Some(popconfirm);
        self.popconfirm = None;
        self
    }

    #[must_use]
    pub fn confirm_description(mut self, description: impl IntoClosure<String>) -> Self {
        self.popconfirm
            .get_or_insert_with(PopconfirmConfig::default)
            .description = Some(description.into_closure());
        self
    }

    #[must_use]
    pub fn confirm_color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.popconfirm
            .get_or_insert_with(PopconfirmConfig::default)
            .confirm_color = Some(color.into_closure());
        self
    }

    #[must_use]
    pub fn confirm_placement(mut self, placement: OverlayPlacement) -> Self {
        self.popconfirm
            .get_or_insert_with(PopconfirmConfig::default)
            .placement = Some(placement);
        self
    }

    #[must_use]
    pub fn confirm_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.popconfirm
            .get_or_insert_with(PopconfirmConfig::default)
            .confirm_label = Some(label.into_closure());
        self
    }

    #[must_use]
    pub fn cancel_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.popconfirm
            .get_or_insert_with(PopconfirmConfig::default)
            .cancel_label = Some(label.into_closure());
        self
    }

    /// 绑定字段切换语义；服务端执行时按快照记录重算目标值。
    #[must_use]
    pub fn toggle(mut self, field: impl Into<String>) -> Self {
        let mut toggle = ToggleAction::make(self.method(), field);
        if self.chrome_configured {
            *toggle.chrome_mut() = self.action.chrome().clone();
        }
        if let Some(vf) = &self.value_field {
            toggle = toggle.value_field(vf.clone());
        }
        self.toggle = Some(toggle);
        self
    }

    #[allow(clippy::wrong_self_convention)]
    #[must_use]
    pub fn from_toggle(mut self, mut toggle: ToggleAction) -> Self {
        if self.chrome_configured {
            *toggle.chrome_mut() = self.action.chrome().clone();
        }
        if let Some(vf) = &self.value_field {
            toggle = toggle.value_field(vf.clone());
        }
        self.toggle = Some(toggle);
        self
    }

    #[must_use]
    pub fn configure_toggle(
        mut self,
        configure: impl FnOnce(ToggleAction) -> ToggleAction,
    ) -> Self {
        let base = self.toggle.take().unwrap_or_else(|| {
            let field = self.value_field.as_deref().unwrap_or(&self.name);
            let mut toggle = ToggleAction::make(self.method(), field);
            if self.chrome_configured {
                *toggle.chrome_mut() = self.action.chrome().clone();
            }
            toggle
        });
        let mut configured = configure(base);
        if let Some(vf) = &self.value_field {
            configured = configured.value_field(vf.clone());
        }
        self.toggle = Some(configured);
        self
    }

    /// 指定 Toggle 或 `ActionSelectColumn` 单动作模式写入提交面的目标字段名。
    #[must_use]
    pub fn value_field(mut self, field: impl Into<String>) -> Self {
        let field = field.into();
        if let Some(toggle) = self.toggle.take() {
            self.toggle = Some(toggle.value_field(field.clone()));
        }
        self.value_field = Some(field);
        self
    }

    /// 单记录轻量编辑弹窗：按行记录预填，使用紧凑尺寸与保存按钮。
    #[must_use]
    pub fn quick_edit(mut self, fields: impl IntoSchema) -> Self {
        let modal = Modal::default()
            .schema(fields)
            .fill_from_record()
            .size(OverlaySize::Sm)
            .submit_label(i18n::msg("fly-save"));
        if !self.chrome_configured {
            self.action = self.action.label(i18n::msg("fly-quick-edit"));
        }
        self.action = self.action.modal(modal.clone());
        self.modal = Some(modal);
        self
    }

    /// 为动作提交面预置固定字段值，常用于批量设值动作。
    #[must_use]
    pub fn bulk_set(mut self, field: impl Into<String>, value: impl Into<Value>) -> Self {
        self.preset_values.insert(field.into(), value.into());
        self
    }

    /// 仅在表格列中展示，不占用行尾 `RowActions` 槽位；开关动作不进详情/编辑页头，弹窗与确认动作仍保留。
    #[must_use]
    pub fn column_only(mut self) -> Self {
        self.column_only = true;
        self
    }

    /// 列表页上不进页头，改放表格工具条右侧选项区，放行、可见与溢出菜单照页头；详情与编辑页没有表格，仍在页头。
    /// 只对 `ActionScope::Page` 有意义，其他范围调用直接 panic。
    #[must_use]
    pub fn in_toolbar(mut self) -> Self {
        assert!(
            self.scope == super::ActionScope::Page,
            "in_toolbar() only applies to ActionScope::Page actions, `{}` is {:?}",
            self.name,
            self.scope
        );
        self.in_toolbar = true;
        self
    }

    /// 列表行与详情、编辑页头都收进「More」菜单，不占平铺名额；菜单里只会有这一项时直接平铺。
    #[must_use]
    pub fn in_more_menu(mut self) -> Self {
        self.in_more_menu = true;
        self
    }

    /// 被表格列认领时仍保留在行尾 `RowActions` 中。
    #[must_use]
    pub fn also_in_row_actions(mut self) -> Self {
        self.also_in_row_actions = true;
        self
    }

    #[must_use]
    pub fn success_notification_with(
        mut self,
        text: impl Fn(&ClosureCtx<'_>) -> String + Send + Sync + 'static,
    ) -> Self {
        self.success_with = Some(Closure::new(text));
        self.success = None;
        self
    }

    #[must_use]
    pub fn visible_if(
        mut self,
        predicate: impl Fn(&ClosureCtx<'_>) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.visibility_rules.push(Closure::new(predicate));
        self
    }

    #[must_use]
    pub fn hidden_if(
        mut self,
        predicate: impl Fn(&ClosureCtx<'_>) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.visibility_rules
            .push(Closure::new(move |ctx| !predicate(ctx)));
        self
    }

    #[must_use]
    pub fn when_field_eq(mut self, field: impl Into<String>, value: impl Into<Value>) -> Self {
        let field = field.into();
        let expected = value.into();
        self.visibility_rules.push(Closure::new(move |ctx| {
            record_field(ctx, &field) == Some(&expected)
        }));
        self
    }

    #[must_use]
    pub fn when_field_in<V, I>(mut self, field: impl Into<String>, values: I) -> Self
    where
        I: IntoIterator<Item = V>,
        V: Into<Value>,
    {
        let field = field.into();
        let allowed: Vec<Value> = values.into_iter().map(Into::into).collect();
        self.visibility_rules.push(Closure::new(move |ctx| {
            record_field(ctx, &field).is_some_and(|actual| allowed.contains(actual))
        }));
        self
    }

    pub(crate) fn is_visible_in(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.visibility_rules.iter().all(|rule| rule.get(ctx))
    }

    pub(crate) fn resolved_chrome(&self, base: ActionChrome) -> ActionChrome {
        let mut chrome = base;
        if !self.visibility_rules.is_empty() {
            let rules = self.visibility_rules.clone();
            let prev = chrome.visible;
            chrome.visible =
                Closure::new(move |ctx| prev.get(ctx) && rules.iter().all(|rule| rule.get(ctx)));
        }
        chrome
    }

    pub(crate) fn fills_from_record(&self) -> bool {
        self.modal.as_ref().is_some_and(Modal::fills_from_record) || self.action.fills_from_record()
    }

    pub(crate) fn effective_modal(&self) -> Option<Modal> {
        if let Some(modal) = &self.modal {
            return Some(modal.clone());
        }
        let schema = self.action.modal_form()?;
        let mut modal = Modal::default().schema(schema);
        if self.action.fills_from_record() {
            modal = modal.fill_from_record();
        }
        Some(modal)
    }

    pub(crate) fn resolve_success_text(
        &self,
        ctx: &ClosureCtx<'_>,
        page: &impl PageLanguage,
        toggle_success: Option<String>,
    ) -> String {
        if let Some(dynamic) = &self.success_with {
            return dynamic.get(ctx);
        }
        if let Some(text) = &self.success {
            return i18n::label(page, text);
        }
        if let Some(text) = toggle_success {
            return text;
        }
        i18n::text(page, "fly-action-completed", &[])
    }
}

fn record_field<'a>(ctx: &ClosureCtx<'a>, field: &str) -> Option<&'a Value> {
    ctx.record()
        .and_then(|rec| lookup(rec, field))
        .or_else(|| ctx.get(field))
}
