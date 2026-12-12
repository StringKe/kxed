use crate::asset::{AssetDescriptor, AssetDescriptorSource, AssetSource};
use crate::sdui::{
    AssetCollector, Assets, AttrBag, ClosureCtx, HtmlBuffer, RenderCtx, RenderSink,
    SchemaComponent, Script, Style, ViewAsset,
};

/// runtime 层的 `RenderCtx` 不认识 schema 类型，schema 层用扩展 trait 补上产品组件的求值入口。求值内核 `ClosureCtx` 与主题槽位同属 schema 层，这条边界让 runtime 不必反向依赖字段与布局类型。
pub trait SchemaRender {
    fn render<C: SchemaComponent>(&self, component: C, sink: &mut RenderSink<'_>);

    fn render_ref<C: SchemaComponent>(&self, component: &C, sink: &mut RenderSink<'_>);

    fn render_to_string<C: SchemaComponent>(&self, component: C) -> String {
        render_to_string(|sink| self.render(component, sink))
    }
}

impl SchemaRender for RenderCtx<'_> {
    fn render<C: SchemaComponent>(&self, component: C, sink: &mut RenderSink<'_>) {
        self.render_ref(&component, sink);
    }

    fn render_ref<C: SchemaComponent>(&self, component: &C, sink: &mut RenderSink<'_>) {
        let ctx = match (self.schema_state(), self.viewer()) {
            (Some(state), Some(viewer)) => ClosureCtx::for_render(
                self.validation_errors(),
                state,
                viewer,
                self.operation(),
                self.is_recovery_enabled(),
            ),
            _ => ClosureCtx::with_validation("", None, self.validation_errors()),
        }
        .with_page_language(*self)
        .with_render_ctx(self);
        component.render_schema(&ctx, sink);
    }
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

fn asset_source_url(source: AssetSource) -> String {
    match source {
        AssetSource::File {
            logical_path,
            content,
        } => {
            let public_path = logical_path.strip_prefix("assets/").unwrap_or(logical_path);
            format!(
                "/_livecell/assets/{:016x}/{public_path}",
                crate::asset::static_content_hash(content)
            )
        }
        AssetSource::Remote(url) => url.to_owned(),
    }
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
    sink.push_asset(ViewAsset::Script {
        src: asset_source_url(script.source),
        defer: script.defer,
        is_module: script.module,
        integrity: None,
    });
}

/// 将 Livecell `Assets` 集合中的全部样式与脚本上浮到 `RenderSink`。
pub fn push_assets(sink: &mut RenderSink<'_>, assets: &Assets) {
    for descriptor in assets.descriptors() {
        match descriptor {
            AssetDescriptor::Style { source, .. } => {
                let href = match source {
                    AssetDescriptorSource::File { url } => format!("/_livecell/{url}"),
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
                    AssetDescriptorSource::File { url } => format!("/_livecell/{url}"),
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

/// 直接向 `RenderSink` 写入带属性的 HTML 元素并执行子节点渲染闭包，零中间分配、不插入 `<!--kx:t-->` 注释。
#[inline]
pub fn write_el(
    sink: &mut RenderSink<'_>,
    tag: &'static str,
    attrs: &AttrBag,
    body: impl FnOnce(&mut RenderSink<'_>),
) {
    sink.buf.push_static("<");
    sink.buf.push_static(tag);
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    body(sink);
    sink.buf.push_static("</");
    sink.buf.push_static(tag);
    sink.buf.push_static(">");
}

/// 直接向 `HtmlBuffer` 写入带属性的 HTML 空元素（如 `<input>`、`<br>`、`<img>`），零中间分配。
#[inline]
pub fn write_void_el(buf: &mut HtmlBuffer, tag: &'static str, attrs: &AttrBag) {
    buf.push_static("<");
    buf.push_static(tag);
    attrs.write_to(buf);
    buf.push_static(">");
}

/// 为 `kxed_view::AttrBag` 提供的 SDUI 语义化扩展方法，支持空格合并 `class`、常见 `data-*`/`aria-*` 与属性集合合并。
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
}

impl AttrBagExt for AttrBag {
    fn class(self, classes: impl AsRef<str>) -> Self {
        let added = classes.as_ref().trim();
        if added.is_empty() {
            return self;
        }
        let existing = self
            .entries()
            .iter()
            .find(|(k, _)| k == "class")
            .and_then(|(_, v)| v.as_deref());
        let merged = match existing {
            Some(prev) if !prev.is_empty() => format!("{prev} {added}"),
            _ => added.to_owned(),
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
            match v {
                Some(val) if k == "class" => {
                    self = self.class(val);
                }
                Some(val) => {
                    self.push_attr(k.clone(), val.clone());
                }
                None => {
                    self = self.bool_attr(k.clone(), true);
                }
            }
        }
        self
    }
}
