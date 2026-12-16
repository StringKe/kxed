//! 按预算遍历 `Value`：先到先写，节点预算用尽或单层超量时在原位写截断说明；键、字符串与路径一律经 `HtmlBuffer` 转义，记录里的 `<script>` 只会是文本。

use super::path::{json_path_child, JsonSegment};
use super::{
    json_style, JsonView, JSON_COPY, JSON_KEY, JSON_META, JSON_NODE, JSON_NOTE, JSON_TREE,
    JSON_VIEW,
};
use crate::sdui::actions::CopyButton;
use crate::sdui::i18n::count;
use crate::sdui::value::truncate;
use crate::sdui::{
    push_style, view, ClosureCtx, HtmlBuffer, PreEscaped, RenderSink, RenderSsr, Size,
};
use serde_json::Value;

/// 渲染一棵只读 JSON 树。它不依赖求值上下文，自定义组件直接调用它；未设置的文案与截断说明按英文补齐。
pub fn render_json<'a>(value: &'a Value, view: &'a JsonView) -> impl RenderSsr + 'a {
    crate::Lazy::new(move |sink| render_json_in(value, view, &ClosureCtx::empty(), sink))
}

/// infolist entry 与表格列的入口：文案与截断说明按 `ctx` 的 page 语言取。
pub(crate) fn render_json_in(
    value: &Value,
    view: &JsonView,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    if view.copy_paths {
        // 复制键在缓冲里渲染，资产收不回来，这里补上它需要的脚本与说明浮层样式。
        crate::sdui::bundles::push_ui_extras(sink);
        push_style(sink, crate::sdui::overlay::overlay_style());
    }
    let view = &view.resolve_labels(ctx);
    let mut walker = Walker {
        view,
        ctx,
        nodes: 0,
        truncated: false,
    };
    let mut root_buf = HtmlBuffer::new();
    walker.node("$", "$", value, 0, &mut root_buf);
    let root_html = root_buf.into_string();
    let view_class = JSON_VIEW.default_classes();
    let label = shown(&view.label);
    let tree_class = JSON_TREE.default_classes();
    let note_class = JSON_NOTE.default_classes();
    let truncated = walker.truncated;
    let truncated_label = shown(&view.truncated_label);
    view! {
        <div class={view_class} role="group" aria-label={label}>
            <ul class={tree_class}>{PreEscaped(&root_html)}</ul>
            @if truncated {
                <p class={note_class} data-json-truncated="true">{truncated_label}</p>
            }
        </div>
    }
    .render_to(sink);
    push_style(sink, json_style());
}

fn render_to_buf(buf: &mut HtmlBuffer, v: impl RenderSsr) {
    let mut assets = crate::sdui::AssetCollector::new();
    let mut sink = RenderSink::new(buf, &mut assets);
    v.render_to(&mut sink);
}

struct Walker<'a, 'c> {
    view: &'a JsonView,
    ctx: &'a ClosureCtx<'c>,
    nodes: usize,
    truncated: bool,
}

impl Walker<'_, '_> {
    fn node(&mut self, key: &str, path: &str, value: &Value, depth: usize, buf: &mut HtmlBuffer) {
        self.nodes += 1;
        let mut copy_buf = HtmlBuffer::new();
        if self.view.copy_paths {
            self.copy_button(path, depth, &mut copy_buf);
        }
        let copy_html = copy_buf.into_string();
        let mut line_buf = HtmlBuffer::new();
        match value {
            Value::Object(map) => {
                let children = map
                    .iter()
                    .map(|(name, child)| (JsonSegment::Key(name), child));
                self.container(
                    key,
                    path,
                    &format!("Object({})", map.len()),
                    children,
                    map.len(),
                    depth,
                    &mut line_buf,
                );
            }
            Value::Array(items) => {
                let children = items
                    .iter()
                    .enumerate()
                    .map(|(index, child)| (JsonSegment::Index(index), child));
                self.container(
                    key,
                    path,
                    &format!("Array({})", items.len()),
                    children,
                    items.len(),
                    depth,
                    &mut line_buf,
                );
            }
            leaf => {
                self.write_key(key, &mut line_buf);
                self.leaf(leaf, &mut line_buf);
            }
        }
        let line_html = line_buf.into_string();
        let node_class = JSON_NODE.default_classes();
        render_to_buf(
            buf,
            view! {
                <li class={node_class} data-json-path={path}>
                    {PreEscaped(&copy_html)}
                    <div class="kxed-json-line">{PreEscaped(&line_html)}</div>
                </li>
            },
        );
    }

    fn write_key(&self, key: &str, buf: &mut HtmlBuffer) {
        let key_class = JSON_KEY.default_classes();
        render_to_buf(
            buf,
            view! {
                <span class={key_class}>{key}</span>
            },
        );
    }

    fn write_meta(&self, meta: &str, buf: &mut HtmlBuffer) {
        let meta_class = JSON_META.default_classes();
        render_to_buf(
            buf,
            view! {
                <span class={meta_class}>{meta}</span>
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn container<'v>(
        &mut self,
        key: &str,
        path: &str,
        meta: &str,
        children: impl Iterator<Item = (JsonSegment<'v>, &'v Value)>,
        len: usize,
        depth: usize,
        buf: &mut HtmlBuffer,
    ) {
        if len == 0 {
            self.write_key(key, buf);
            self.write_meta(meta, buf);
            return;
        }
        if depth >= self.view.max_depth {
            self.truncated = true;
            self.write_key(key, buf);
            self.write_meta(meta, buf);
            self.note(&count(self.ctx, "sdui-json-more", len), buf);
            return;
        }
        let mut items_buf = HtmlBuffer::new();
        let mut written = 0;
        for (segment, child) in children {
            if written >= self.view.max_items || self.nodes >= self.view.max_nodes {
                self.truncated = true;
                break;
            }
            let label = match segment {
                JsonSegment::Key(name) => truncate(name, self.view.max_string),
                JsonSegment::Index(index) => index.to_string(),
            };
            self.node(
                &label,
                &json_path_child(path, segment),
                child,
                depth + 1,
                &mut items_buf,
            );
            written += 1;
        }
        if written < len {
            let node_class = JSON_NODE.default_classes();
            let note_class = JSON_NOTE.default_classes();
            let more_text = count(self.ctx, "sdui-json-more", len - written);
            render_to_buf(
                &mut items_buf,
                view! {
                    <li class={node_class}>
                        <span class={note_class}>{&more_text}</span>
                    </li>
                },
            );
        }
        let items_html = items_buf.into_string();
        let is_open = depth < self.view.expand_depth;
        let key_class = JSON_KEY.default_classes();
        let meta_class = JSON_META.default_classes();
        let tree_class = JSON_TREE.default_classes();
        render_to_buf(
            buf,
            view! {
                <details open={is_open}>
                    <summary>
                        <span class={key_class}>{key}</span>
                        <span class={meta_class}>{meta}</span>
                    </summary>
                    <ul class={tree_class}>{PreEscaped(&items_html)}</ul>
                </details>
            },
        );
    }

    fn leaf(&self, value: &Value, buf: &mut HtmlBuffer) {
        let (kind, text, note) = match value {
            Value::String(text) => {
                let chars = text.chars().count();
                let shown = serde_json::to_string(&truncate(text, self.view.max_string))
                    .expect("string serializes");
                let note = (chars > self.view.max_string)
                    .then(|| count(self.ctx, "sdui-json-chars", chars));
                ("string", shown, note)
            }
            Value::Number(number) => ("number", number.to_string(), None),
            Value::Bool(flag) => ("boolean", flag.to_string(), None),
            _ => ("null", "null".to_string(), None),
        };
        let kind_class = format!("kxed-json-{kind}");
        let note_class = JSON_NOTE.default_classes();
        render_to_buf(
            buf,
            view! {
                <span class={&kind_class}>{&text}</span>
                @if let Some(note) = &note {
                    <span class={note_class}>{note.as_str()}</span>
                }
            },
        );
    }

    fn note(&self, text: &str, buf: &mut HtmlBuffer) {
        let note_class = JSON_NOTE.default_classes();
        render_to_buf(
            buf,
            view! {
                <span class={note_class}>{text}</span>
            },
        );
    }

    /// 可见文字保持简短，完整路径写进可访问名称：读屏用户能听到复制的是哪一个节点。
    /// 只有整段（根节点）的复制键挂 Tooltip，其余节点的说明写进 title，节点多时 DOM 不随之膨胀。
    fn copy_button(&self, path: &str, depth: usize, buf: &mut HtmlBuffer) {
        let slot_class = JSON_COPY.default_classes();
        let label = shown(&self.view.copy_label);
        let aria_label = format!("{label} {path}");
        let copied = self.ctx.sdui("sdui-copied");
        let button = crate::Lazy::new(|sink: &mut RenderSink<'_>| {
            CopyButton::make(path)
                .label(label)
                .aria_label(aria_label.as_str())
                .copied_label(copied.as_str())
                .size(Size::Xs)
                .tooltip(depth == 0)
                .render_with_context(self.ctx, sink)
        });
        render_to_buf(buf, view! { <span class={slot_class}>{button}</span> });
    }
}

fn shown(label: &Option<String>) -> &str {
    label.as_deref().unwrap_or_default()
}
