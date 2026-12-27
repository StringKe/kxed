use crate::asset::{AssetDescriptor, AssetDescriptorSource, AssetSource};
use crate::sdui::{
    AssetCollector, Assets, AttrBag, HtmlBuffer, Lazy, RenderCtx, RenderSink, RenderSsr,
    RenderSsrExt, SchemaComponent, Script, Style, ViewAsset,
};

/// runtime 层的 `RenderCtx` 不认识 schema 类型，schema 层用扩展 trait 补上产品组件的求值入口。求值内核 `ClosureCtx` 与主题槽位同属 schema 层，这条边界让 runtime 不必反向依赖字段与布局类型。
pub trait SchemaRender: Sized {
    fn render<C: SchemaComponent>(self, component: C) -> impl RenderSsr;

    fn render_ref<C: SchemaComponent>(self, component: &C) -> impl RenderSsr;

    fn render_to_string<C: SchemaComponent>(self, component: C) -> String {
        self.render(component).render_to_string()
    }
}

impl SchemaRender for RenderCtx<'_> {
    fn render<C: SchemaComponent>(self, component: C) -> impl RenderSsr {
        Lazy::new(move |sink| render_component(&self, &component, sink))
    }

    fn render_ref<C: SchemaComponent>(self, component: &C) -> impl RenderSsr {
        Lazy::new(move |sink| render_component(&self, component, sink))
    }
}

/// `Widget::body` 等拿到 `ClosureCtx` 的位置也能在 `view!` 里写 `{ctx.render(组件)}`，不必先拼进 `Group` 再 `render_schema`。
#[cfg(test)]
#[test]
fn a_closure_ctx_renders_a_component_like_render_schema() {
    use crate::sdui::{ClosureCtx, EmptyValue, RenderOperation, Viewer};
    let (errors, record, viewer) = (
        Default::default(),
        serde_json::json!({}),
        Viewer::anonymous(),
    );
    let ctx = ClosureCtx::for_render(&errors, &record, &viewer, RenderOperation::Direct, false);
    let direct = render_to_string(|sink| EmptyValue::make().render_schema(&ctx, sink));
    assert!(!direct.is_empty());
    assert_eq!((&ctx).render(EmptyValue::make()).render_to_string(), direct);
}

impl SchemaRender for &crate::sdui::ClosureCtx<'_> {
    fn render<C: SchemaComponent>(self, component: C) -> impl RenderSsr {
        Lazy::new(move |sink| component.render_schema(self, sink))
    }

    fn render_ref<C: SchemaComponent>(self, component: &C) -> impl RenderSsr {
        Lazy::new(move |sink| component.render_schema(self, sink))
    }
}

fn render_component(
    ctx: &RenderCtx<'_>,
    component: &impl SchemaComponent,
    sink: &mut RenderSink<'_>,
) {
    let context = super::resource::closure_ctx(ctx).with_render_ctx(ctx);
    component.render_schema(&context, sink);
}

/// 在独立 `HtmlBuffer` 与 `AssetCollector` 中执行渲染回调并返回最终 HTML 字符串。
pub fn render_to_string(f: impl FnOnce(&mut RenderSink<'_>)) -> String {
    let mut buf = HtmlBuffer::new();
    let mut assets = AssetCollector::new();
    let mut sink = RenderSink::new(&mut buf, &mut assets);
    f(&mut sink);
    buf.into_string()
}

/// 在独立 `HtmlBuffer` 与 `AssetCollector` 中执行渲染回调并返回 HTML 字符串与上浮资产清单。
pub fn render_with_assets(f: impl FnOnce(&mut RenderSink<'_>)) -> (String, kxed_view::Assets) {
    let mut buf = HtmlBuffer::new();
    let mut assets = AssetCollector::new();
    let mut sink = RenderSink::new(&mut buf, &mut assets);
    f(&mut sink);
    (buf.into_string(), assets.finish())
}

pub(crate) fn asset_source_url(source: AssetSource) -> String {
    match source {
        AssetSource::File {
            logical_path,
            content,
        } => {
            let public_path = logical_path.strip_prefix("assets/").unwrap_or(logical_path);
            format!(
                "{}/assets/{:016x}/{public_path}",
                crate::asset::DEFAULT_ENDPOINT,
                crate::asset::static_content_hash(content)
            )
        }
        AssetSource::Remote(url) => url.to_owned(),
    }
}

/// 随视图一起登记样式，按组件的输出顺序收集，页面内去重。
pub fn stylesheet(style: Style) -> impl RenderSsr {
    Lazy::new(move |sink| push_style(sink, style))
}

/// 将 Livecell 静态 `Style` 资产上浮到 `RenderSink`。
pub fn push_style(sink: &mut RenderSink<'_>, style: Style) {
    sink.push_asset(ViewAsset::StyleSheet {
        href: asset_source_url(style.source),
        integrity: None,
    });
}

/// 将 Livecell 静态 `Script` 资产上浮到 `RenderSink`。
pub fn push_script(sink: &mut RenderSink<'_>, script: Script) {
    sink.push_asset(script_asset(script));
}

pub(super) fn script_asset(script: Script) -> ViewAsset {
    ViewAsset::Script {
        src: asset_source_url(script.source),
        defer: script.defer,
        is_module: script.module,
        integrity: None,
    }
}

/// 将 Livecell `Assets` 集合中的全部样式与脚本上浮到 `RenderSink`。
impl RenderSsr for Assets {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        push_assets(sink, self);
    }
}

pub fn push_assets(sink: &mut RenderSink<'_>, assets: &Assets) {
    for descriptor in assets.descriptors() {
        match descriptor {
            AssetDescriptor::Style { source, .. } => {
                let href = match source {
                    AssetDescriptorSource::File { url } => {
                        format!("{}/{url}", crate::asset::DEFAULT_ENDPOINT)
                    }
                    AssetDescriptorSource::Remote { url } => url.into_owned(),
                };
                sink.push_asset(ViewAsset::StyleSheet {
                    href,
                    integrity: None,
                });
            }
            AssetDescriptor::Script {
                source,
                defer,
                module,
                ..
            } => {
                let src = match source {
                    AssetDescriptorSource::File { url } => {
                        format!("{}/{url}", crate::asset::DEFAULT_ENDPOINT)
                    }
                    AssetDescriptorSource::Remote { url } => url.into_owned(),
                };
                sink.push_asset(ViewAsset::Script {
                    src,
                    defer,
                    is_module: module,
                    integrity: None,
                });
            }
        }
    }
}

fn value_of<'a>(attributes: &'a AttrBag, name: &str) -> Option<&'a str> {
    let (_, value) = attributes.entries().iter().find(|(key, _)| key == name)?;
    value.as_deref().filter(|value| !value.is_empty())
}

fn join_style(first: &str, second: &str) -> String {
    format!("{};{second}", first.trim_end().trim_end_matches(';'))
}

/// 为 `kxed_view::AttrBag` 提供的 SDUI 语义化扩展方法，支持合并 `class` 与 `style`、常见 `data-*`/`aria-*` 与属性集合合并。
pub trait AttrBagExt: Sized {
    fn class(self, classes: impl AsRef<str>) -> Self;
    fn data(self, key: &str, value: impl Into<String>) -> Self;
    fn aria(self, key: &str, value: impl Into<String>) -> Self;
    fn id(self, id: impl Into<String>) -> Self;
    fn name(self, name: impl Into<String>) -> Self;
    fn role(self, role: impl Into<String>) -> Self;
    fn tabindex(self, index: i32) -> Self;
    fn title(self, title: impl Into<String>) -> Self;
    fn boolean(self, name: impl Into<String>, enabled: bool) -> Self;
    fn merge(self, other: &AttrBag) -> Self;
    /// 写入调用方给的属性：`class` 与 `style` 接在已有值后面，其余同名覆盖。
    fn extra(self, name: impl Into<String>, value: impl Into<String>) -> Self;
    /// 写入框架自己的 style 声明，排在已有声明之前，调用方的同名声明因此仍然生效。
    fn base_style(self, declarations: impl AsRef<str>) -> Self;
}

impl AttrBagExt for AttrBag {
    fn class(self, classes: impl AsRef<str>) -> Self {
        let added = classes.as_ref().trim();
        if added.is_empty() {
            return self;
        }
        let merged = match value_of(&self, "class") {
            Some(prev) => format!("{prev} {added}"),
            None => added.to_owned(),
        };
        self.attr("class", merged)
    }

    fn data(self, key: &str, value: impl Into<String>) -> Self {
        self.attr(format!("data-{key}"), value)
    }

    fn aria(self, key: &str, value: impl Into<String>) -> Self {
        self.attr(format!("aria-{key}"), value)
    }

    fn id(self, id: impl Into<String>) -> Self {
        self.attr("id", id)
    }

    fn name(self, name: impl Into<String>) -> Self {
        self.attr("name", name)
    }

    fn role(self, role: impl Into<String>) -> Self {
        self.attr("role", role)
    }

    fn tabindex(self, index: i32) -> Self {
        self.attr("tabindex", index.to_string())
    }

    fn title(self, title: impl Into<String>) -> Self {
        self.attr("title", title)
    }

    fn boolean(self, name: impl Into<String>, enabled: bool) -> Self {
        self.bool_attr(name, enabled)
    }

    fn merge(mut self, other: &AttrBag) -> Self {
        for (k, v) in other.entries() {
            self = match v {
                Some(val) => self.extra(k.clone(), val.clone()),
                None => self.bool_attr(k.clone(), true),
            };
        }
        self
    }

    fn extra(self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let (name, value) = (name.into(), value.into());
        match name.as_str() {
            "class" => self.class(value),
            "style" => {
                let style = match value_of(&self, "style") {
                    Some(prev) => join_style(prev, &value),
                    None => value,
                };
                self.attr(name, style)
            }
            _ => self.attr(name, value),
        }
    }

    fn base_style(self, declarations: impl AsRef<str>) -> Self {
        let declarations = declarations.as_ref();
        let style = match value_of(&self, "style") {
            Some(next) => join_style(declarations, next),
            None => declarations.to_owned(),
        };
        self.attr("style", style)
    }
}
