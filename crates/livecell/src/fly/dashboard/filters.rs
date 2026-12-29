//! 仪表盘全局筛选栏：`DashboardFilters` 承载日期范围、租户与业务维度，变更时统一下发给全部 `DashboardWidget` 并发刷新。

use crate::sdui::schema::derived::{FieldSet, covers};
use crate::sdui::schema::{ClosureCtx, IntoSchema, Schema};
use crate::sdui::{
    Action, Color, ComponentEvent, ComponentOperation, EventCtx, RenderCtx, RenderSsr,
    SchemaComponentExt, SchemaRender, stylesheet,
};
use kxed_view::view;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// 应用全局筛选并并发刷新全部卡片的动作名。
pub const ACTION_FILTER_APPLY: &str = "$dashboard.filter.apply";

/// 重置全局筛选为默认值并刷新全部卡片的动作名。
pub const ACTION_FILTER_RESET: &str = "$dashboard.filter.reset";

/// 全局筛选字段在 field store 中的根命名空间。
pub const FILTER_FIELD_ROOT: &str = "$dashboard_filters";

/// 仪表盘当前生效的全局筛选值集合。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DashboardFilters {
    values: BTreeMap<String, Value>,
}

impl DashboardFilters {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.values.insert(key.into(), value.into());
        self
    }

    pub fn set(&mut self, key: impl Into<String>, value: impl Into<Value>) {
        self.values.insert(key.into(), value.into());
    }

    pub fn remove(&mut self, key: &str) -> Option<Value> {
        self.values.remove(key)
    }

    pub fn clear(&mut self) {
        self.values.clear();
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.values.get(key)
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.values
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        self.values.get(key).and_then(Value::as_bool)
    }

    pub fn get_i64(&self, key: &str) -> Option<i64> {
        self.values.get(key).and_then(Value::as_i64)
    }

    /// 便捷读取日期范围筛选（如 `start_date` / `end_date`）。
    pub fn date_range(&self, start_key: &str, end_key: &str) -> (Option<&str>, Option<&str>) {
        (self.get_str(start_key), self.get_str(end_key))
    }

    /// 便捷读取租户维度筛选（默认键 `"tenant"`）。
    pub fn tenant(&self) -> Option<&str> {
        self.get_str("tenant")
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn values(&self) -> &BTreeMap<String, Value> {
        &self.values
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.values.iter().map(|(k, v)| (k.as_str(), v))
    }

    pub fn to_value(&self) -> Value {
        let map: Map<String, Value> = self
            .values
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        Value::Object(map)
    }

    pub(super) fn merge_object(&mut self, map: &Map<String, Value>) {
        for (k, v) in map {
            if v.is_null() || v.as_str().is_some_and(str::is_empty) {
                self.values.remove(k);
            } else {
                self.values.insert(k.clone(), v.clone());
            }
        }
    }
}

/// 从 `ACTION_FILTER_APPLY` 或 `field:$dashboard_filters.<key>` 更新事件中提取新的全局筛选值。
pub(super) fn apply_event(
    event: &ComponentEvent,
    ctx: &EventCtx<'_>,
    current: &DashboardFilters,
) -> Option<DashboardFilters> {
    if let Some(field) = event
        .target
        .strip_prefix("field:")
        .and_then(|path| path.strip_prefix(FILTER_FIELD_ROOT)?.strip_prefix('.'))
        && let ComponentOperation::Update { value } = &event.operation
    {
        let mut next = current.clone();
        if value.is_null() || value.as_str().is_some_and(str::is_empty) {
            next.remove(field);
        } else {
            next.set(field, value.clone());
        }
        return Some(next);
    }
    if event.target != ACTION_FILTER_APPLY {
        return None;
    }
    let mut next = current.clone();
    if let Some(store_filters) = ctx
        .field_store()
        .get(FILTER_FIELD_ROOT)
        .and_then(Value::as_object)
    {
        next.merge_object(store_filters);
    }
    if let ComponentOperation::Call { params, .. } = &event.operation
        && let Some(Value::Object(map)) = params.first()
    {
        next.merge_object(map);
    }
    Some(next)
}

pub(super) fn closure_ctx<'a>(ctx: &'a RenderCtx<'a>, state: &'a Value) -> ClosureCtx<'a> {
    let base = match ctx.viewer() {
        Some(viewer) => ClosureCtx::for_render(
            ctx.validation_errors(),
            state,
            viewer,
            ctx.operation(),
            ctx.is_recovery_enabled(),
        ),
        None => ClosureCtx::with_validation("", None, ctx.validation_errors()),
    };
    base.with_page_language(*ctx).with_render_ctx(ctx)
}

/// 筛选栏的 schema 与 mount 时预取的 `Select::options_async` 选项；render 同步，只读已取好的结果。
pub(super) struct FilterBar {
    pub schema: Option<Schema>,
    pub options: Map<String, Value>,
    /// `.live()` 字段的全名。
    live: Vec<String>,
}

impl FilterBar {
    pub(super) fn new(schema: Option<Schema>) -> Self {
        Self {
            schema,
            options: Map::new(),
            live: Vec::new(),
        }
    }

    /// 回写目标是否落在 `.live()` 字段上；其余字段的值等「筛选」时才取数。
    pub(super) fn is_live(&self, target: &str) -> bool {
        target
            .strip_prefix("field:")
            .is_some_and(|path| self.live.iter().any(|name| covers(name, path)))
    }

    pub(super) async fn load(
        &mut self,
        viewer: &crate::sdui::Viewer,
        language: &crate::sdui::Language,
    ) -> Result<(), crate::fly::ResourceError> {
        let Some(schema) = &self.schema else {
            return Ok(());
        };
        self.options = crate::sdui::fields::select::async_options::load_schema_options(
            schema,
            Some(FILTER_FIELD_ROOT),
            viewer,
            language,
        )
        .await?;
        let errors = BTreeMap::new();
        let state = Value::Object(Map::new());
        let ctx = ClosureCtx::for_render(
            &errors,
            &state,
            viewer,
            crate::sdui::RenderOperation::Direct,
            false,
        )
        .with_language(language.locale(), language.catalog());
        let mut fields = FieldSet::default();
        fields.source(schema.clone().into_schema());
        fields.include_hidden_containers();
        fields.keep_namespace(FILTER_FIELD_ROOT);
        self.live = fields
            .entries(&ctx)
            .into_iter()
            .filter(|entry| entry.field.live.is_some())
            .map(|entry| entry.name)
            .collect();
        Ok(())
    }
}

/// 渲染仪表盘全局筛选栏（包含 Schema 表单与筛选/重置按钮）。
pub(super) fn render_bar<'a>(
    schema: &'a Schema,
    options: &Map<String, Value>,
    filters: &DashboardFilters,
    ctx: &'a RenderCtx<'a>,
) -> impl RenderSsr + 'a {
    let state = serde_json::json!({
        FILTER_FIELD_ROOT: filters.to_value(),
        crate::sdui::fields::select::async_options::ASYNC_OPTIONS_KEY: options,
    });
    let apply = ctx.render(
        Action::make(ACTION_FILTER_APPLY)
            .label(crate::sdui::i18n::msg("sdui-filters-apply"))
            .color(Color::Primary),
    );
    let reset = ctx.render(
        Action::make(ACTION_FILTER_RESET)
            .label(crate::sdui::i18n::msg("sdui-filters-reset"))
            .variant_default(),
    );
    let bar = view! {
        <section class="kxed-dashboard-filters" data-kxed-dashboard-filters="true">
            <div class="kxed-dashboard-filters-fields">
                {schema.view_in(&closure_ctx(ctx, &state))}
            </div>
            <div class="kxed-dashboard-filters-actions">
                {(&apply, &reset)}
            </div>
        </section>
    };
    (
        stylesheet(crate::sdui::style!(file: "assets/widget.css")),
        bar,
    )
}
