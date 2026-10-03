//! Transfer 的数据源：静态条目、远程当前页、目标栏展示信息与存在性判定。
//! 渲染与校验共用这一份配置，两边对「哪些 id 存在」的结论因此一致。

use crate::schema::{Closure, ClosureCtx, IntoClosure};
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone)]
pub struct TransferItem {
    key: Closure<String>,
    label: Closure<String>,
    description: Option<Closure<String>>,
    disabled: Closure<bool>,
}

impl TransferItem {
    pub fn new(key: impl IntoClosure<String>, label: impl IntoClosure<String>) -> Self {
        Self {
            key: key.into_closure(),
            label: label.into_closure(),
            description: None,
            disabled: Closure::value(false),
        }
    }

    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    /// 禁用项不能被勾选移动，已在目标栏里的禁用项也不能被移出。
    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }

    pub(super) fn resolve(&self, ctx: &ClosureCtx<'_>) -> Resolved {
        Resolved {
            key: self.key.get(ctx),
            label: self.label.get(ctx),
            description: self
                .description
                .as_ref()
                .map(|description| description.get(ctx))
                .filter(|text| !text.is_empty()),
            disabled: self.disabled.get(ctx),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Resolved {
    pub key: String,
    pub label: String,
    pub description: Option<String>,
    pub disabled: bool,
}

type Contains = Arc<dyn Fn(&str, &ClosureCtx<'_>) -> bool + Send + Sync>;

#[derive(Clone, Default)]
pub(super) struct Source {
    pub items: Vec<TransferItem>,
    pub page: Option<Closure<Vec<TransferItem>>>,
    pub selected: Option<Closure<Vec<TransferItem>>>,
    pub contains: Option<Contains>,
}

impl Source {
    pub fn is_remote(&self) -> bool {
        self.page.is_some()
    }

    pub fn statics(&self, ctx: &ClosureCtx<'_>) -> Vec<Resolved> {
        self.items.iter().map(|item| item.resolve(ctx)).collect()
    }

    pub fn page(&self, ctx: &ClosureCtx<'_>) -> Vec<Resolved> {
        resolve_all(self.page.as_ref(), ctx)
    }

    /// 能给目标 id 找到展示信息的全部条目：静态条目优先，其次目标栏闭包，最后当前页。
    pub fn known(&self, ctx: &ClosureCtx<'_>) -> Vec<Resolved> {
        let mut known = self.statics(ctx);
        known.extend(resolve_all(self.selected.as_ref(), ctx));
        known.extend(self.page(ctx));
        known
    }

    pub fn check(&self, value: Option<&Value>, ctx: &ClosureCtx<'_>) -> Result<(), String> {
        let Some(ids) = ids(value) else {
            return Err("The :attribute field must be a list of ids.".to_string());
        };
        if ids.is_empty() {
            return Ok(());
        }
        let known = match self.contains {
            Some(_) => Vec::new(),
            None => self.known(ctx),
        };
        let exists = |id: &str| match &self.contains {
            Some(contains) => contains(id, ctx),
            None => known.iter().any(|item| item.key == id),
        };
        match ids.iter().find(|id| !exists(id)) {
            Some(id) => Err(format!(
                "The :attribute field contains an unknown item {id}."
            )),
            None => Ok(()),
        }
    }
}

fn resolve_all(
    closure: Option<&Closure<Vec<TransferItem>>>,
    ctx: &ClosureCtx<'_>,
) -> Vec<Resolved> {
    closure
        .map(|closure| {
            closure
                .get(ctx)
                .iter()
                .map(|item| item.resolve(ctx))
                .collect()
        })
        .unwrap_or_default()
}

/// store 里的取值归一成 id 列表。缺席与 null 是空列表，数组里出现对象或嵌套数组时整体判为非法。
pub(super) fn ids(value: Option<&Value>) -> Option<Vec<String>> {
    let text = |value: &Value| match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    };
    match value {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(Value::Array(items)) => items.iter().map(text).collect(),
        Some(value) => text(value).map(|id| vec![id]),
    }
}
