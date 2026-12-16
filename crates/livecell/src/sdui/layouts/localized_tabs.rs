//! 多语言字段页签组：按语言列表批量生成 `Tabs`，以 `<field>.<locale>` 嵌套路径自动回显与提交 JSON 对象。

use super::{Tab, TabPlacement, Tabs, TabsType};
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ColumnSpan, IntoClosure, IntoSchema,
    Schema, SchemaComponent, Size, Surface,
};
use crate::sdui::table::escape_segment;
use crate::sdui::{push_assets, Assets, RenderSink};
use serde_json::{Map, Value};
use std::sync::Arc;

/// 多语言页签的单个语种条目：语言代码（用于字段路径后缀与 URL slug）和页签展示标签。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalizedLocale {
    pub code: String,
    pub label: String,
}

impl LocalizedLocale {
    pub fn new(code: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            label: label.into(),
        }
    }
}

impl From<&str> for LocalizedLocale {
    fn from(code: &str) -> Self {
        Self::new(code, code)
    }
}

impl From<String> for LocalizedLocale {
    fn from(code: String) -> Self {
        Self {
            label: code.clone(),
            code,
        }
    }
}

impl<C: Into<String>, L: Into<String>> From<(C, L)> for LocalizedLocale {
    fn from((code, label): (C, L)) -> Self {
        Self::new(code, label)
    }
}

type LocaleSchemaBuilder = Arc<dyn Fn(&str, &ClosureCtx<'_>) -> Schema + Send + Sync>;

/// 多语言字段组封装：传入语言列表与字段构造器，自动生成 `Tabs` 并支持 `<field>.<locale>` JSON 对象双向拆装。
pub struct LocalizedTabs {
    name: Closure<String>,
    locales: Vec<LocalizedLocale>,
    builder: LocaleSchemaBuilder,
    active: Closure<usize>,
    persist: bool,
    path: String,
    query: String,
    kind: TabsType,
    placement: TabPlacement,
    size: Closure<Size>,
    surface: Closure<Surface>,
    span: ColumnSpan,
    assets: Assets,
}

impl LocalizedTabs {
    /// 按语言列表和每个语种的 `Schema` 构造器生成多语言页签组。
    pub fn make<L, S, F>(
        name: impl IntoClosure<String>,
        locales: impl IntoIterator<Item = L>,
        build: F,
    ) -> Self
    where
        L: Into<LocalizedLocale>,
        S: IntoSchema,
        F: Fn(&str) -> S + Send + Sync + 'static,
    {
        let locales = locales.into_iter().map(Into::into).collect();
        let builder: LocaleSchemaBuilder = Arc::new(move |locale, ctx| {
            let source = build(locale).into_schema();
            source.get(ctx)
        });
        Self {
            name: name.into_closure(),
            locales,
            builder,
            active: Closure::value(0),
            persist: false,
            path: String::new(),
            query: String::new(),
            kind: TabsType::Line,
            placement: TabPlacement::Top,
            size: Closure::value(Size::Sm),
            surface: Closure::value(Surface::default()),
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    /// 单字段多语言快捷构造器：自动生成 `<field_name>.<locale>` 路径并传给组件构造器。
    pub fn field<L, C, F>(
        field_name: impl Into<String>,
        locales: impl IntoIterator<Item = L>,
        build: F,
    ) -> Self
    where
        L: Into<LocalizedLocale>,
        C: SchemaComponent,
        F: Fn(String, &str) -> C + Send + Sync + 'static,
    {
        let base = field_name.into();
        let tab_name = format!("{base}_locales");
        Self::make(tab_name, locales, move |locale| {
            let path = Self::field_path(&base, locale);
            Schema::new().component(build(path, locale))
        })
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);

    pub fn active(mut self, active: impl IntoClosure<usize>) -> Self {
        self.active = active.into_closure();
        self
    }

    pub fn persist_tab(mut self) -> Self {
        self.persist = true;
        self
    }

    pub fn location(mut self, path: impl Into<String>, query: Option<&str>) -> Self {
        self.path = path.into();
        self.query = query
            .unwrap_or_default()
            .trim_start_matches('?')
            .to_string();
        self
    }

    pub fn card(mut self) -> Self {
        self.kind = TabsType::Card;
        self
    }

    pub fn placement(mut self, placement: TabPlacement) -> Self {
        self.placement = placement;
        self
    }

    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    pub fn surface(mut self, surface: impl IntoClosure<Surface>) -> Self {
        self.surface = surface.into_closure();
        self
    }

    /// 返回 `<field>.<locale>` 嵌套字段路径；对含 `.` 等保留字符的 locale 做单段转义，避免路径拆裂。
    pub fn field_path(field: &str, locale: &str) -> String {
        format!("{field}.{}", escape_segment(locale))
    }

    /// 从记录中提取多语言 JSON 对象（兼容 JSON 字符串），补齐声明语种的缺省空串（含 `Value::Null` 归一）用于表单回显。
    pub fn unpack_object(record: &Value, field: &str, locales: &[&str]) -> Map<String, Value> {
        let parsed = parse_localized_map(record.get(field).unwrap_or(&Value::Null));
        locales
            .iter()
            .map(|locale| ((*locale).to_owned(), normalized_value(&parsed, locale)))
            .collect()
    }

    /// 就地将多语言 JSON 值（对象或 JSON 字符串）拆装写入表单初始状态对象 `target[field]`。
    pub fn unpack_into(
        target: &mut Map<String, Value>,
        field: &str,
        source: &Value,
        locales: &[&str],
    ) {
        let parsed = parse_localized_map(source);
        let nested = locales
            .iter()
            .map(|locale| (escape_segment(locale), normalized_value(&parsed, locale)))
            .collect();
        target.insert(field.to_owned(), Value::Object(nested));
    }

    /// 从表单提交数据聚合多语言 JSON 对象（兼容嵌套、转义段与扁平键），忽略空值与纯空白文本。
    pub fn pack_object(data: &Value, field: &str, locales: &[&str]) -> Map<String, Value> {
        let mut out = Map::new();
        for locale in locales {
            let escaped = escape_segment(locale);
            let value = data
                .get(field)
                .and_then(|obj| {
                    obj.get(*locale)
                        .or_else(|| obj.get(&escaped))
                        .or_else(|| lookup_nested(obj, locale))
                })
                .or_else(|| data.get(Self::field_path(field, locale)))
                .or_else(|| data.get(format!("{field}.{locale}")));
            let Some(value) = value else {
                continue;
            };
            match value {
                Value::Null => continue,
                Value::String(text) if text.trim().is_empty() => continue,
                other => {
                    out.insert((*locale).to_owned(), other.clone());
                }
            }
        }
        out
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let tabs = self.locales.iter().map(|locale| {
            let schema = (self.builder)(&locale.code, ctx);
            let tab = Tab::make(locale.label.clone())
                .slug(locale.code.clone())
                .schema(schema);
            match kxed_i18n::Locale::parse(&locale.code) {
                Ok(parsed) => tab.dir(parsed.direction().as_str()),
                Err(_) => tab,
            }
        });
        let mut inner = Tabs::make(self.name.get(ctx))
            .tabs(tabs)
            .active(self.active.get(ctx))
            .placement(self.placement)
            .size(self.size.get(ctx))
            .surface(self.surface.get(ctx))
            .with_span(self.span.clone());
        if self.persist {
            inner = inner
                .persist_tab()
                .location(self.path.clone(), Some(self.query.as_str()));
        }
        if self.kind == TabsType::Card {
            inner = inner.card();
        }
        inner.render_with_context(ctx, sink);
        push_assets(sink, &self.assets);
    }
}

fn normalized_value(parsed: &Map<String, Value>, locale: &str) -> Value {
    match parsed.get(locale) {
        Some(Value::Null) | None => Value::String(String::new()),
        Some(other) => other.clone(),
    }
}

fn lookup_nested<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = root;
    for segment in path.split('.') {
        current = current.get(segment)?;
    }
    Some(current)
}

fn parse_localized_map(source: &Value) -> Map<String, Value> {
    match source {
        Value::Object(map) => map.clone(),
        Value::String(text) => serde_json::from_str::<Value>(text)
            .ok()
            .and_then(|val| val.as_object().cloned())
            .unwrap_or_default(),
        _ => Map::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdui::{RenderOperation, TextInput, Viewer};
    use serde_json::json;
    use std::collections::BTreeMap;

    #[test]
    fn builder_evaluates_with_real_closure_ctx_and_handles_dotted_locale_and_null() {
        let tabs = LocalizedTabs::make("i18n", [("zh.CN", "中文")], |locale| {
            let path = LocalizedTabs::field_path("title", locale);
            move |ctx: &ClosureCtx<'_>| {
                let prefix = ctx
                    .get("prefix")
                    .and_then(Value::as_str)
                    .unwrap_or("default");
                Schema::new().component(TextInput::make(path.clone()).placeholder(prefix))
            }
        });
        let mut form = Map::new();
        LocalizedTabs::unpack_into(
            &mut form,
            "title",
            &json!({"zh.CN": "首页", "en.US": null}),
            &["zh.CN", "en.US"],
        );
        form.insert("prefix".to_owned(), json!("ctx-ok"));
        let state = Value::Object(form);
        let errors = BTreeMap::new();
        let viewer = Viewer::anonymous();
        let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
        let html = crate::sdui::render_to_string(|sink| tabs.render_with_context(&ctx, sink));
        assert!(html.contains("placeholder=\"ctx-ok\""), "{html}");
        assert!(html.contains("value=\"首页\""), "{html}");
        let unpacked =
            LocalizedTabs::unpack_object(&json!({"title": {"zh.CN": null}}), "title", &["zh.CN"]);
        assert_eq!(unpacked.get("zh.CN"), Some(&json!("")));
    }

    proptest::proptest! {
        #[test]
        fn unpack_pack_round_trips_arbitrary_and_dotted_locales(
            val_a in "[a-zA-Z0-9 _-]{0,20}",
            val_b in "[a-zA-Z0-9 _-]{0,20}",
            as_null in proptest::bool::ANY,
        ) {
            let locales = ["zh-CN", "en.US", "pt.BR"];
            let mut src = Map::new();
            src.insert("zh-CN".to_owned(), json!(val_a));
            src.insert("en.US".to_owned(), if as_null { Value::Null } else { json!(val_b) });
            src.insert("pt.BR".to_owned(), Value::Null);
            let record = json!({"title": src});
            let unpacked = LocalizedTabs::unpack_object(&record, "title", &locales);
            proptest::prop_assert_eq!(unpacked.get("pt.BR"), Some(&json!("")));
            let packed_obj = LocalizedTabs::pack_object(&json!({"title": unpacked}), "title", &locales);
            let mut form = Map::new();
            LocalizedTabs::unpack_into(&mut form, "title", &record["title"], &locales);
            let packed_form = LocalizedTabs::pack_object(&Value::Object(form), "title", &locales);
            proptest::prop_assert_eq!(&packed_obj, &packed_form);
            if val_a.trim().is_empty() {
                proptest::prop_assert!(!packed_obj.contains_key("zh-CN"));
            } else {
                proptest::prop_assert_eq!(packed_obj.get("zh-CN"), Some(&json!(val_a)));
            }
            if as_null || val_b.trim().is_empty() {
                proptest::prop_assert!(!packed_obj.contains_key("en.US"));
            } else {
                proptest::prop_assert_eq!(packed_obj.get("en.US"), Some(&json!(val_b)));
            }
            proptest::prop_assert!(!packed_obj.contains_key("pt.BR"));
        }
    }
}
