//! 按预算遍历 `Value`：先到先写，节点预算用尽或单层超量时在原位写截断说明；键、字符串与路径一律经 `HtmlBuffer` 转义，记录里的 `<script>` 只会是文本。

use super::path::{json_path_child, JsonSegment};
use super::{
    json_style, JsonView, JSON_COPY, JSON_KEY, JSON_META, JSON_NODE, JSON_NOTE, JSON_TREE,
    JSON_VIEW,
};
use crate::sdui::i18n::count;
use crate::sdui::value::truncate;
use crate::sdui::{push_style, ClosureCtx, HtmlBuffer, RenderSink};
use serde_json::Value;

/// 渲染一棵只读 JSON 树。它不依赖求值上下文，自定义组件直接调用它；未设置的文案与截断说明按英文补齐。
pub fn render_json(value: &Value, view: &JsonView, sink: &mut RenderSink<'_>) {
    render_json_in(value, view, &ClosureCtx::empty(), sink);
}

/// infolist entry 与表格列的入口：文案与截断说明按 `ctx` 的 page 语言取。
pub(crate) fn render_json_in(
    value: &Value,
    view: &JsonView,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let view = &view.resolve_labels(ctx);
    let mut walker = Walker {
        view,
        ctx,
        nodes: 0,
        truncated: false,
    };
    sink.buf.push_static("<div class=\"");
    sink.buf.push_attr_escaped(JSON_VIEW.default_classes());
    sink.buf.push_static("\" role=\"group\" aria-label=\"");
    sink.buf.push_attr_escaped(shown(&view.label));
    sink.buf.push_static("\"><ul class=\"");
    sink.buf.push_attr_escaped(JSON_TREE.default_classes());
    sink.buf.push_static("\">");
    walker.node("$", "$", value, 0, sink.buf);
    sink.buf.push_static("</ul>");
    if walker.truncated {
        sink.buf.push_static("<p class=\"");
        sink.buf.push_attr_escaped(JSON_NOTE.default_classes());
        sink.buf.push_static("\" data-json-truncated=\"true\">");
        sink.buf.push_escaped(shown(&view.truncated_label));
        sink.buf.push_static("</p>");
    }
    sink.buf.push_static("</div>");
    push_style(sink, json_style());
}

struct Walker<'a, 'c> {
    view: &'a JsonView,
    ctx: &'a ClosureCtx<'c>,
    nodes: usize,
    truncated: bool,
}

impl Walker<'_, '_> {
    fn node(
        &mut self,
        key: &str,
        path: &str,
        value: &Value,
        depth: usize,
        buf: &mut HtmlBuffer,
    ) {
        self.nodes += 1;
        buf.push_static("<li class=\"");
        buf.push_attr_escaped(JSON_NODE.default_classes());
        buf.push_static("\" data-json-path=\"");
        buf.push_attr_escaped(path);
        buf.push_static("\">");
        if self.view.copy_paths {
            self.copy_button(path, buf);
        }
        buf.push_static("<div class=\"kxed-json-line\">");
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
                    buf,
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
                    buf,
                );
            }
            leaf => {
                self.write_key(key, buf);
                self.leaf(leaf, buf);
            }
        }
        buf.push_static("</div></li>");
    }

    fn write_key(&self, key: &str, buf: &mut HtmlBuffer) {
        buf.push_static("<span class=\"");
        buf.push_attr_escaped(JSON_KEY.default_classes());
        buf.push_static("\">");
        buf.push_escaped(key);
        buf.push_static("</span>");
    }

    fn write_meta(&self, meta: &str, buf: &mut HtmlBuffer) {
        buf.push_static("<span class=\"");
        buf.push_attr_escaped(JSON_META.default_classes());
        buf.push_static("\">");
        buf.push_escaped(meta);
        buf.push_static("</span>");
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
        if depth < self.view.expand_depth {
            buf.push_static("<details open><summary>");
        } else {
            buf.push_static("<details><summary>");
        }
        self.write_key(key, buf);
        self.write_meta(meta, buf);
        buf.push_static("</summary><ul class=\"");
        buf.push_attr_escaped(JSON_TREE.default_classes());
        buf.push_static("\">");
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
            self.node(&label, &json_path_child(path, segment), child, depth + 1, buf);
            written += 1;
        }
        if written < len {
            buf.push_static("<li class=\"");
            buf.push_attr_escaped(JSON_NODE.default_classes());
            buf.push_static("\">");
            self.note(&count(self.ctx, "sdui-json-more", len - written), buf);
            buf.push_static("</li>");
        }
        buf.push_static("</ul></details>");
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
        buf.push_static("<span class=\"kxed-json-");
        buf.push_static(kind);
        buf.push_static("\">");
        buf.push_escaped(&text);
        buf.push_static("</span>");
        if let Some(note) = note {
            self.note(&note, buf);
        }
    }

    fn note(&self, text: &str, buf: &mut HtmlBuffer) {
        buf.push_static("<span class=\"");
        buf.push_attr_escaped(JSON_NOTE.default_classes());
        buf.push_static("\">");
        buf.push_escaped(text);
        buf.push_static("</span>");
    }

    /// 可见文字保持简短，完整路径写进可访问名称：读屏用户能听到复制的是哪一个节点。
    fn copy_button(&self, path: &str, buf: &mut HtmlBuffer) {
        buf.push_static("<button type=\"button\" class=\"");
        buf.push_attr_escaped(JSON_COPY.default_classes());
        buf.push_static("\" data-livecell-copy=\"");
        buf.push_attr_escaped(path);
        buf.push_static("\" aria-label=\"");
        buf.push_attr_escaped(&format!("{} {path}", shown(&self.view.copy_label)));
        buf.push_static("\">");
        buf.push_escaped(shown(&self.view.copy_label));
        buf.push_static("</button>");
    }
}

fn shown(label: &Option<String>) -> &str {
    label.as_deref().unwrap_or_default()
}
