//! 树的合同：勾选联动算法、渲染出的 aria 与键盘落点、搜索过滤与重挂后的 store 读回。断言基于公开 API 与渲染出的 HTML。

mod check;
mod invariants;
mod render;
mod search;

use crate::sdui::schema::{ClosureCtx, SchemaComponentExt};
use crate::sdui::{RenderOperation, SchemaComponent, TreeNode, Viewer};
use serde_json::Value;
use std::collections::BTreeMap;

/// 两层目录：`docs` 下有两个叶子，`src` 下有一个子目录 `bin` 和一个叶子。
fn nodes() -> Vec<TreeNode> {
    vec![
        TreeNode::new("docs", "Docs").children([
            TreeNode::new("readme", "Readme").leaf(),
            TreeNode::new("guide", "User Guide").leaf(),
        ]),
        TreeNode::new("src", "Src").children([
            TreeNode::new("bin", "Bin").children([TreeNode::new("cli", "cli.rs").leaf()]),
            TreeNode::new("lib", "lib.rs").leaf(),
        ]),
    ]
}

fn render_with(store: Value, component: impl SchemaComponent) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &store, &viewer, RenderOperation::Direct, false);
    component.render_schema_to_string(&ctx)
}

/// 某个节点 treeitem 开始标签里的全部属性文本。
fn item_tag<'a>(html: &'a str, id: &str) -> &'a str {
    let marker = format!("data-kxed-tree-id=\"{id}\"");
    let at = html
        .find(&marker)
        .unwrap_or_else(|| panic!("treeitem {id} missing\n{html}"));
    let start = html[..at].rfind("<li").expect("treeitem start");
    let end = at + html[at..].find('>').expect("treeitem end");
    &html[start..end]
}
