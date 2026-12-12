//! Cascader 与 TreeSelect 的跨组件合同：同一棵树、同一组勾选，在三档 `ShowChecked` 下给出同样的展示值，切换同一个节点后给出同样的提交值。

use super::checked::Checked;
use super::tree::Node;
use super::CascaderOption;
use crate::sdui::schema::ClosureCtx;
use crate::sdui::tree::{toggle_check, TreeIndex};
use crate::sdui::{
    conduct, RenderOperation, SchemaComponentExt, ShowChecked, TreeNode, TreeSelect, TreeState,
    Viewer,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn continents() -> Vec<Node> {
    let ctx = ClosureCtx::empty();
    [
        CascaderOption::new("asia", "Asia").children([
            CascaderOption::new("cn", "China"),
            CascaderOption::new("jp", "Japan"),
        ]),
        CascaderOption::new("eu", "Europe").children([
            CascaderOption::new("de", "Germany"),
            CascaderOption::new("fr", "France").disabled(),
        ]),
    ]
    .iter()
    .map(|option| option.resolve(&ctx))
    .collect()
}

fn continent_tree() -> TreeState {
    TreeState::new(
        "regions",
        [
            TreeNode::new("asia", "Asia").children([
                TreeNode::new("cn", "China").leaf(),
                TreeNode::new("jp", "Japan").leaf(),
            ]),
            TreeNode::new("eu", "Europe").children([
                TreeNode::new("de", "Germany").leaf(),
                TreeNode::new("fr", "France").leaf().disabled(),
            ]),
        ],
    )
    .checkable()
}

/// 两棵树里 id 全树唯一，TreeSelect 的 id 就是 Cascader 路径的末段。
fn continent_path(id: &str) -> Vec<String> {
    let parent = match id {
        "cn" | "jp" => Some("asia"),
        "de" | "fr" => Some("eu"),
        _ => None,
    };
    parent.into_iter().chain([id]).map(str::to_string).collect()
}

fn last_segments(paths: Vec<Vec<String>>) -> String {
    let ids: Vec<String> = paths
        .into_iter()
        .filter_map(|path| path.last().cloned())
        .collect();
    ids.join(",")
}

/// TreeSelect 提交用的 hidden input 的值。
fn tree_select_value(checked: Value, strategy: ShowChecked) -> String {
    let tree = continent_tree();
    let select = TreeSelect::make("region", &tree).show_checked_strategy(strategy);
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let store = json!({ "region": checked });
    let ctx = ClosureCtx::for_render(&errors, &store, &viewer, RenderOperation::Direct, false);
    let html = select.render_schema_to_string(&ctx);
    let at = html.find("type=\"hidden\"").expect("hidden input");
    let tag = &html[html[..at].rfind("<input").expect("input start")..];
    let tag = &tag[..tag.find('>').expect("input end")];
    let Some(value) = tag.split(" value=\"").nth(1) else {
        return String::new();
    };
    value[..value.find('"').expect("value end")].to_string()
}

#[test]
fn cascader_and_tree_select_fold_and_toggle_the_same_way() {
    let roots = continents();
    let index = TreeIndex::new(continent_tree().nodes());
    let strategies = [ShowChecked::All, ShowChecked::Parent, ShowChecked::Child];
    let cases: [(&[&str], [&str; 3]); 4] = [
        (&["cn"][..], ["cn", "cn", "cn"]),
        (&["asia"][..], ["asia,cn,jp", "asia", "cn,jp"]),
        (&["eu"][..], ["eu,de", "eu", "de"]),
        (
            &["asia", "de"][..],
            ["asia,cn,jp,eu,de", "asia,eu", "cn,jp,de"],
        ),
    ];
    for (ids, expected) in cases {
        let paths: Vec<Vec<String>> = ids.iter().map(|id| continent_path(id)).collect();
        let checked = Checked::new(&roots, &paths);
        let keys = ids.iter().map(|id| id.to_string());
        let conducted = conduct(continent_tree().nodes(), keys).checked;
        for (strategy, expected) in strategies.into_iter().zip(expected) {
            let shown = last_segments(checked.values(strategy));
            assert_eq!(shown, expected, "{ids:?} {strategy:?}");
            assert_eq!(
                tree_select_value(json!(ids), strategy),
                expected,
                "{ids:?} {strategy:?}"
            );
            for target in ["jp", "eu", "fr"] {
                let next = toggle_check(&index, &conducted, target, false)
                    .unwrap_or_else(|| conducted.clone());
                assert_eq!(
                    last_segments(checked.toggled(&continent_path(target), strategy)),
                    tree_select_value(json!(next), strategy),
                    "{ids:?} {strategy:?} toggle {target}"
                );
            }
        }
    }
}
