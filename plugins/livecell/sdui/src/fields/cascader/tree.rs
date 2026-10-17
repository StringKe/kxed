//! Cascader 的选项树。声明用 `CascaderOption`，每次渲染与校验先整体求值成 `Node`，
//! 路径查找、末级判定与搜索展开都在求值后的树上进行。

use crate::schema::{Closure, ClosureCtx, IntoClosure};
use serde_json::Value;

#[derive(Clone)]
pub struct CascaderOption {
    value: Closure<String>,
    label: Closure<String>,
    disabled: Closure<bool>,
    lazy: bool,
    children: Vec<CascaderOption>,
}

impl CascaderOption {
    pub fn new(value: impl IntoClosure<String>, label: impl IntoClosure<String>) -> Self {
        Self {
            value: value.into_closure(),
            label: label.into_closure(),
            disabled: Closure::value(false),
            lazy: false,
            children: Vec::new(),
        }
    }

    pub fn children(mut self, children: impl IntoIterator<Item = CascaderOption>) -> Self {
        self.children.extend(children);
        self
    }

    /// 下一级尚未加载。展开它会写 `{name}:active`，应用在 event 里取回子级，再由
    /// `options_with` 连同 children 一起交回；没有 children 之前它不算末级。
    pub fn lazy(mut self) -> Self {
        self.lazy = true;
        self
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }

    pub(super) fn resolve(&self, ctx: &ClosureCtx<'_>) -> Node {
        Node {
            value: self.value.get(ctx),
            label: self.label.get(ctx),
            disabled: self.disabled.get(ctx),
            lazy: self.lazy,
            children: self
                .children
                .iter()
                .map(|child| child.resolve(ctx))
                .collect(),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Node {
    pub value: String,
    pub label: String,
    pub disabled: bool,
    pub lazy: bool,
    pub children: Vec<Node>,
}

impl Node {
    pub fn is_leaf(&self) -> bool {
        !self.lazy && self.children.is_empty()
    }

    pub fn is_expandable(&self) -> bool {
        !self.is_leaf()
    }
}

pub(super) type Path = Vec<String>;

/// 沿路径逐级取节点，任一段找不到时返回 `None`。
pub(super) fn chain<'a>(roots: &'a [Node], path: &[String]) -> Option<Vec<&'a Node>> {
    let mut level = roots;
    let mut nodes = Vec::with_capacity(path.len());
    for segment in path {
        let node = level.iter().find(|node| &node.value == segment)?;
        nodes.push(node);
        level = &node.children;
    }
    Some(nodes)
}

/// 路径的展示文本。树里找不到的段按原值显示，校验会另外报错。
pub(super) fn labels(roots: &[Node], path: &[String]) -> Vec<String> {
    let mut level = roots;
    path.iter()
        .map(
            |segment| match level.iter().find(|node| &node.value == segment) {
                Some(node) => {
                    level = &node.children;
                    node.label.clone()
                }
                None => {
                    level = &[];
                    segment.clone()
                }
            },
        )
        .collect()
}

/// 搜索时可供选择的全部路径，按树的先序排列。`parents` 为真时非末级节点也可选。
pub(super) fn flatten(roots: &[Node], parents: bool) -> Vec<(Path, Vec<&Node>)> {
    fn walk<'a>(
        nodes: &'a [Node],
        prefix: &mut Vec<&'a Node>,
        parents: bool,
        out: &mut Vec<(Path, Vec<&'a Node>)>,
    ) {
        for node in nodes {
            prefix.push(node);
            if node.is_leaf() || parents {
                let path = prefix.iter().map(|node| node.value.clone()).collect();
                out.push((path, prefix.clone()));
            }
            walk(&node.children, prefix, parents, out);
            prefix.pop();
        }
    }
    let mut out = Vec::new();
    walk(roots, &mut Vec::new(), parents, &mut out);
    out
}

/// 一条路径的 JSON 形态：字符串或数字段的数组，单个标量视作一段路径。
pub(super) fn parse_path(value: &Value) -> Option<Path> {
    let text = |value: &Value| match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    };
    match value {
        Value::Array(segments) => segments.iter().map(text).collect(),
        value => text(value).map(|segment| vec![segment]),
    }
}

/// 字段值按单选或多选解析。`None` 表示形状不对，缺席与 null 是空值。
pub(super) fn parse_value(value: Option<&Value>, multiple: bool) -> Option<Vec<Path>> {
    let value = match value {
        None | Some(Value::Null) => return Some(Vec::new()),
        Some(value) => value,
    };
    if !multiple {
        let path = parse_path(value)?;
        return Some(if path.is_empty() {
            Vec::new()
        } else {
            vec![path]
        });
    }
    match value {
        Value::Array(paths) => paths.iter().map(parse_path).collect(),
        _ => None,
    }
}
