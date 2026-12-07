//! 多语言字段页签组：按语言列表批量生成 `Tabs`，以 `<field>.<locale>` 嵌套路径自动回显与提交 JSON 对象。

use super::{Tab, TabPlacement, Tabs, TabsType};
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ColumnSpan, IntoClosure, IntoSchema,
    Schema, SchemaComponent, Size, Surface,
};
use crate::sdui::{Assets, Html};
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

impl From<(&str, &str)> for LocalizedLocale {
    fn from((code, label): (&str, &str)) -> Self {
        Self::new(code, label)
    }
}

impl From<(&str, String)> for LocalizedLocale {
    fn from((code, label): (&str, String)) -> Self {
        Self::new(code, label)
    }
}

impl From<(String, String)> for LocalizedLocale {
    fn from((code, label): (String, String)) -> Self {
        Self::new(code, label)
    }
}

type LocaleSchemaBuilder = Arc<dyn Fn(&str) -> Schema + Send + Sync>;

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
        let builder: LocaleSchemaBuilder = Arc::new(move |locale| {
            let source = build(locale).into_schema();
            source.get(&ClosureCtx::empty())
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
            size: Closure::value(Size::Md),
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

    /// 返回 `<field>.<locale>` 嵌套字段路径。
    pub fn field_path(field: &str, locale: &str) -> String {
        format!("{field}.{locale}")
    }

    /// 从记录中提取多语言 JSON 对象（兼容 JSON 字符串），补齐声明语种的缺省空串用于表单回显。
    pub fn unpack_object(record: &Value, field: &str, locales: &[&str]) -> Map<String, Value> {
        let source = record.get(field).unwrap_or(&Value::Null);
        let parsed = parse_localized_map(source);
        let mut out = Map::new();
        for locale in locales {
            let value = parsed
                .get(*locale)
                .cloned()
                .unwrap_or_else(|| Value::String(String::new()));
            out.insert((*locale).to_owned(), value);
        }
        out
    }

    /// 就地将多语言 JSON 值（对象或 JSON 字符串）拆装写入表单初始状态对象 `target[field]`。
    pub fn unpack_into(
        target: &mut Map<String, Value>,
        field: &str,
        source: &Value,
        locales: &[&str],
    ) {
        let parsed = parse_localized_map(source);
        let mut nested = Map::new();
        for locale in locales {
            let value = parsed
                .get(*locale)
                .cloned()
                .unwrap_or_else(|| Value::String(String::new()));
            nested.insert((*locale).to_owned(), value);
        }
        target.insert(field.to_owned(), Value::Object(nested));
    }

    /// 从表单提交数据聚合多语言 JSON 对象（同时兼容嵌套 `data[field][locale]` 与扁平 `data["field.locale"]`），忽略空值与纯空白文本。
    pub fn pack_object(data: &Value, field: &str, locales: &[&str]) -> Map<String, Value> {
        let mut out = Map::new();
        for locale in locales {
            let value = data
                .get(field)
                .and_then(|obj| obj.get(*locale))
                .or_else(|| data.get(Self::field_path(field, locale)));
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

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let tabs = self.locales.iter().map(|locale| {
            let schema = (self.builder)(&locale.code);
            Tab::make(locale.label.clone())
                .slug(locale.code.clone())
                .schema(schema)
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
        inner.render_with_context(ctx).with_assets(&self.assets)
    }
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
