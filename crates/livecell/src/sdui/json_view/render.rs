//! 按预算遍历 `Value`：先到先写，节点预算用尽或单层超量时在原位写截断说明；键、字符串与路径一律经 `Html::text` 或属性转义，记录里的 `<script>` 只会是文本。

use super::path::{json_path_child, JsonSegment};
use super::{
    json_style, JsonView, JSON_COPY, JSON_KEY, JSON_META, JSON_NODE, JSON_NOTE, JSON_TREE,
    JSON_VIEW,
};
use crate::sdui::i18n::count;
use crate::sdui::value::truncate;
use crate::sdui::{
    ClosureCtx, Html, HtmlButton, HtmlDetails, HtmlDiv, HtmlLi, HtmlP, HtmlSpan, HtmlSummary,
    HtmlUl, ToHtml,
};
use serde_json::Value;

/// 渲染一棵只读 JSON 树。它不依赖求值上下文，自定义组件直接调用它；未设置的文案与截断说明按英文补齐。
pub fn render_json(value: &Value, view: &JsonView) -> Html {
    render_json_in(value, view, &ClosureCtx::empty())
}

/// infolist entry 与表格列的入口：文案与截断说明按 `ctx` 的 page 语言取。
pub(crate) fn render_json_in(value: &Value, view: &JsonView, ctx: &ClosureCtx<'_>) -> Html {
    let view = &view.resolve_labels(ctx);
    let mut walker = Walker {
        view,
        ctx,
        nodes: 0,
        truncated: false,
    };
    let root = walker.node(Html::text("$"), "$", value, 0);
    let mut container = HtmlDiv::new()
        .class(JSON_VIEW.default_classes())
        .role("group")
        .aria("label", shown(&view.label))
        .child(HtmlUl::new().class(JSON_TREE.default_classes()).child(root));
    if walker.truncated {
        container = container.child(
            HtmlP::new()
                .class(JSON_NOTE.default_classes())
                .data("json-truncated", "true")
                .child(Html::text(shown(&view.truncated_label))),
        );
    }
    container.to_html().style(json_style())
}

struct Walker<'a, 'c> {
    view: &'a JsonView,
    ctx: &'a ClosureCtx<'c>,
    nodes: usize,
    truncated: bool,
}

impl Walker<'_, '_> {
    fn node(&mut self, key: Html, path: &str, value: &Value, depth: usize) -> Html {
        self.nodes += 1;
        let key = HtmlSpan::new()
            .class(JSON_KEY.default_classes())
            .child(key)
            .to_html();
        let body = match value {
            Value::Object(map) => {
                let children = map
                    .iter()
                    .map(|(name, child)| (JsonSegment::Key(name), child));
                self.container(
                    key,
                    path,
                    format!("Object({})", map.len()),
                    children,
                    map.len(),
                    depth,
                )
            }
            Value::Array(items) => {
                let children = items
                    .iter()
                    .enumerate()
                    .map(|(index, child)| (JsonSegment::Index(index), child));
                self.container(
                    key,
                    path,
                    format!("Array({})", items.len()),
                    children,
                    items.len(),
                    depth,
                )
            }
            leaf => Html::fragment([key, self.leaf(leaf)]),
        };
        let line = HtmlDiv::new().class("kxed-json-line").child(body);
        let mut item = HtmlLi::new()
            .class(JSON_NODE.default_classes())
            .data("json-path", path);
        // 复制键绝对定位到树右缘，先于正文写出才落在本行首行的高度上，嵌套层的键也与根节点对齐成一列。
        if self.view.copy_paths {
            item = item.child(self.copy_button(path));
        }
        item.child(line).to_html()
    }

    fn container<'v>(
        &mut self,
        key: Html,
        path: &str,
        meta: String,
        children: impl Iterator<Item = (JsonSegment<'v>, &'v Value)>,
        len: usize,
        depth: usize,
    ) -> Html {
        let meta = HtmlSpan::new()
            .class(JSON_META.default_classes())
            .child(Html::text(&meta))
            .to_html();
        if len == 0 {
            return Html::fragment([key, meta]);
        }
        if depth >= self.view.max_depth {
            self.truncated = true;
            return Html::fragment([
                key,
                meta,
                self.note(&count(self.ctx, "sdui-json-more", len)),
            ]);
        }
        let mut list = HtmlUl::new().class(JSON_TREE.default_classes());
        let mut written = 0;
        for (segment, child) in children {
            if written >= self.view.max_items || self.nodes >= self.view.max_nodes {
                self.truncated = true;
                break;
            }
            let label = match segment {
                JsonSegment::Key(name) => Html::text(&truncate(name, self.view.max_string)),
                JsonSegment::Index(index) => Html::text(&index.to_string()),
            };
            list = list.child(self.node(label, &json_path_child(path, segment), child, depth + 1));
            written += 1;
        }
        if written < len {
            list = list.child(
                HtmlLi::new()
                    .class(JSON_NODE.default_classes())
                    .child(self.note(&count(self.ctx, "sdui-json-more", len - written))),
            );
        }
        let mut details = HtmlDetails::new();
        if depth < self.view.expand_depth {
            details = details.open();
        }
        details
            .child(HtmlSummary::new().child(key).child(meta))
            .child(list)
            .to_html()
    }

    fn leaf(&self, value: &Value) -> Html {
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
        let value = HtmlSpan::new()
            .class(format!("kxed-json-{kind}"))
            .child(Html::text(&text))
            .to_html();
        match note {
            Some(note) => Html::fragment([value, self.note(&note)]),
            None => value,
        }
    }

    fn note(&self, text: &str) -> Html {
        HtmlSpan::new()
            .class(JSON_NOTE.default_classes())
            .child(Html::text(text))
            .to_html()
    }

    /// 可见文字保持简短，完整路径写进可访问名称：读屏用户能听到复制的是哪一个节点。
    fn copy_button(&self, path: &str) -> Html {
        HtmlButton::new()
            .r#type("button")
            .class(JSON_COPY.default_classes())
            .data("livecell-copy", path)
            .aria("label", format!("{} {path}", shown(&self.view.copy_label)))
            .child(Html::text(shown(&self.view.copy_label)))
            .to_html()
    }
}

fn shown(label: &Option<String>) -> &str {
    label.as_deref().unwrap_or_default()
}
