//! 用户提交在执行闸门（授权、表单校验、乐观锁版本冲突）处被拦下时，交给宿主与资源回调留痕的描述。
//! 引擎不认识审计存储，宿主经 [`super::ProcedureRunner::denied`] 与 [`super::ProcedureRunner::submit_rejected`] 接入。

use super::{ComponentFuture, Viewer};
use std::sync::Arc;

/// 一次留痕最多记下的记录标识数。
pub const MAX_DENIED_IDS: usize = 100;
/// 每个记录标识最多保留的字节数。
pub const MAX_DENIED_ID_BYTES: usize = 128;
const HASH_PREFIX_CHARS: usize = 12;

/// 一次被拒的提交：`subject` 是资源的稳定名字，`operation` 是被拒的操作或动作名，`ids` 是浏览器提交的目标标识。
/// 浏览器可能提交伪造或无法解析的标识。保留前 100 个，每个在 UTF-8 字符边界截到最多 128 字节。
/// 长哈希（令牌摘要）只留前 12 个字符加 `…`，完整值不进审计。`truncated` 只统计超出数量上限的标识。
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
            kept.push(clip(mask_hashes(&id), MAX_DENIED_ID_BYTES));
        }
    }
    (kept, truncated)
}

/// 令牌摘要这类长哈希只留前 [`HASH_PREFIX_CHARS`] 个字符，足够对上记录又不能拿来冒用；UUID、ULID、雪花 ID 都短于阈值，原样保留。
fn mask_hashes(id: &str) -> String {
    let in_run = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '/' | '=');
    let mut masked = String::new();
    let mut rest = id;
    while !rest.is_empty() {
        let run = rest.find(|c| !in_run(c)).unwrap_or(rest.len());
        let (token, tail) = rest.split_at(run);
        if is_hash(token) {
            masked.push_str(&token[..HASH_PREFIX_CHARS]);
            masked.push('…');
        } else {
            masked.push_str(token);
        }
        let separators = tail.find(in_run).unwrap_or(tail.len());
        masked.push_str(&tail[..separators]);
        rest = &tail[separators..];
    }
    masked
}

/// 十六进制从 SHA-1 的 40 位起算；Base64 从 256 位的 43 位起算，并要求大小写与数字都有，避免误伤长的英文标识。
fn is_hash(token: &str) -> bool {
    let has = |class: fn(&u8) -> bool| token.as_bytes().iter().any(class);
    (token.len() >= 40 && token.bytes().all(|byte| byte.is_ascii_hexdigit()))
        || (token.len() >= 43
            && has(u8::is_ascii_uppercase)
            && has(u8::is_ascii_lowercase)
            && has(u8::is_ascii_digit))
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

    #[test]
    fn token_hashes_are_recorded_as_a_short_prefix_and_ordinary_ids_stay_whole() {
        let hex = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        let base64 = "n4bQgYhMfWWaL-qgxVrQFaO_TxsrC4Is0V1sFbDwCgg";
        let ids = [
            hex.to_owned(),
            format!("growth:{hex}"),
            base64.to_owned(),
            "260294169217363968".to_owned(),
            "0199c7a2-7f3e-7c11-9d53-2f6f1f0c8a11".to_owned(),
            "a_long_but_perfectly_readable_role_key_of_the_app".to_owned(),
        ];
        let expected = [
            "9f86d081884c…",
            "growth:9f86d081884c…",
            "n4bQgYhMfWWa…",
            "260294169217363968",
            "0199c7a2-7f3e-7c11-9d53-2f6f1f0c8a11",
            "a_long_but_perfectly_readable_role_key_of_the_app",
        ];
        assert_eq!(
            DeniedSubmit::new("Token", "revoke", ids.clone()).ids,
            expected
        );
        let rejection = SubmitRejection::new("Token", "revoke", SubmitRejectionKind::Denied, ids);
        assert_eq!(rejection.ids, expected);
    }
}
