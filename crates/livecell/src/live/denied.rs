//! 用户提交在执行闸门（授权、表单校验、乐观锁版本冲突）处被拦下时，交给宿主与资源回调留痕的描述。
//! 引擎不认识审计存储，宿主经 [`super::ProcedureRunner::denied`] 与 [`super::ProcedureRunner::submit_rejected`] 接入。

use super::{ComponentFuture, Viewer};
use std::sync::Arc;

/// 一次留痕最多记下的记录标识数。
pub const MAX_DENIED_IDS: usize = 100;
/// 每个记录标识最多保留的字节数。
pub const MAX_DENIED_ID_BYTES: usize = 128;

/// 一次被拒的提交：`subject` 是资源的稳定名字，`operation` 是被拒的操作或动作名，`ids` 是浏览器提交的目标标识。
/// 标识来自浏览器，伪造的、解析不了的同样在内，构造时按 [`MAX_DENIED_IDS`] 与 [`MAX_DENIED_ID_BYTES`] 截断，`truncated` 记下截掉的个数。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DeniedSubmit {
    pub subject: String,
    pub operation: String,
    pub ids: Vec<String>,
    pub truncated: usize,
}

impl DeniedSubmit {
    pub fn new(
        subject: impl Into<String>,
        operation: impl Into<String>,
        ids: impl IntoIterator<Item = String>,
    ) -> Self {
        let (ids, truncated) = bound_ids(ids);
        Self {
            subject: subject.into(),
            operation: operation.into(),
            ids,
            truncated,
        }
    }
}

/// 提交在 Fly 执行闸门处被拦下的原因分类；仅在真正提交动作/保存/删除时触发，绝不在页面渲染权限预检时触发。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SubmitRejectionKind {
    /// 权限闸门（`access` / `authorize_action` / `authorize_batch`）或写方法返回 `Denied` 拒绝。
    Denied,
    /// 表单声明式校验器（`Validator`）拦截。
    Validation,
    /// 乐观锁版本冲突（含编辑页要求重载后仍尝试保存，或写方法返回 `VersionConflict`）。
    VersionConflict,
}

/// 一次在执行闸门被拦下的提交事件，供宿主全局钩子与 `ResourceContract::on_submit_rejected` 留痕。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SubmitRejection {
    pub subject: String,
    pub operation: String,
    pub kind: SubmitRejectionKind,
    pub ids: Vec<String>,
    pub truncated: usize,
    /// 校验拦截时失败的字段名列表；其它分类默认为空。
    pub fields: Vec<String>,
}

impl SubmitRejection {
    pub fn new(
        subject: impl Into<String>,
        operation: impl Into<String>,
        kind: SubmitRejectionKind,
        ids: impl IntoIterator<Item = String>,
    ) -> Self {
        let (ids, truncated) = bound_ids(ids);
        Self {
            subject: subject.into(),
            operation: operation.into(),
            kind,
            ids,
            truncated,
            fields: Vec::new(),
        }
    }

    /// 附加校验拦截时受阻的字段名列表。
    #[must_use]
    pub fn with_fields(mut self, fields: impl IntoIterator<Item = String>) -> Self {
        self.fields = fields.into_iter().collect();
        self
    }
}

/// 宿主级提交拒绝观察钩子：每当 Fly 执行闸门拦截提交（越权、表单校验、版本冲突）时触发。
pub type SubmitRejectionHook =
    Arc<dyn Fn(Viewer, SubmitRejection) -> ComponentFuture<'static, ()> + Send + Sync>;

fn bound_ids(ids: impl IntoIterator<Item = String>) -> (Vec<String>, usize) {
    let mut kept = Vec::new();
    let mut truncated = 0;
    for id in ids {
        if kept.len() == MAX_DENIED_IDS {
            truncated += 1;
        } else {
            kept.push(clip(id, MAX_DENIED_ID_BYTES));
        }
    }
    (kept, truncated)
}

/// 在不超过 `max` 字节的最后一个字符边界处截断。
fn clip(mut text: String, max: usize) -> String {
    if text.len() > max {
        let end = (0..=max)
            .rev()
            .find(|&i| text.is_char_boundary(i))
            .unwrap_or(0);
        text.truncate(end);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_supplied_ids_are_bounded_in_count_and_bytes() {
        let ids = (0..MAX_DENIED_IDS + 3).map(|index| format!("{index}"));
        let submit = DeniedSubmit::new("Order", "delete", ids);
        assert_eq!(submit.ids.len(), MAX_DENIED_IDS);
        assert_eq!(submit.truncated, 3);

        let long = "订".repeat(MAX_DENIED_ID_BYTES);
        let submit = DeniedSubmit::new("Order", "delete", [long]);
        assert!(submit.ids[0].len() <= MAX_DENIED_ID_BYTES);
        assert_eq!(submit.ids[0].len() % "订".len(), 0);
    }
}
