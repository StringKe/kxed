//! 上传描述符的解析与防篡改判定。字段值是浏览器可写的 JSON，restore 通道同样能覆盖它，因此渲染任何链接前必须在服务端确认 token 的形状与签发前缀。
//! 判定 fail-closed：只要有一项不成立就整条拒绝，绝不把可疑 token 拼进 href 或 src。

use super::accept;
use crate::sdui::Viewer;
use serde_json::Value;
use std::sync::Arc;

/// 被拒原因是文案目录 key，列表渲染时按 page 的语言取说明。
pub(super) const INVALID: &str = "sdui-file-invalid";
pub(super) const TOO_LARGE: &str = "sdui-file-too-large";
pub(super) const TOO_SMALL: &str = "sdui-file-too-small";
pub(super) const UNSUPPORTED: &str = "sdui-file-unsupported";
pub(super) const TOO_MANY: &str = "sdui-file-too-many";

/// 规则拒绝进字段错误，与同 crate 其它规则一样带 `:attribute`；列表里的被拒说明仍用上面的短文案。
pub(in crate::sdui::fields) fn rule_message(reason: &str) -> &'static str {
    match reason {
        TOO_LARGE => "sdui-rule-file-too-large",
        TOO_SMALL => "sdui-rule-file-too-small",
        UNSUPPORTED => "sdui-rule-file-unsupported",
        TOO_MANY => "sdui-rule-file-too-many",
        _ => "sdui-rule-file-invalid",
    }
}

/// 应用注入的 token 校验，例如按 viewer 的租户验签。抽成别名是为了让持有它的结构保持可读的类型形状。
pub(in crate::sdui::fields) type TokenCheck = Arc<dyn Fn(&str, &Viewer) -> bool + Send + Sync>;

/// 一条通过判定的上传描述符。字段与 runtime 的 `UploadedFile` 同形，但只有 `entries` 判定通过才能构造出来，因此持有它就意味着 token 已经过形状校验。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct UploadedDescriptor {
    token: String,
    name: String,
    content_type: String,
    size: u64,
    url: Option<String>,
}

impl UploadedDescriptor {
    pub(super) fn token(&self) -> &str {
        &self.token
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn content_type(&self) -> &str {
        &self.content_type
    }

    pub(super) fn size(&self) -> u64 {
        self.size
    }

    pub(super) fn url(&self) -> Option<&str> {
        self.url.as_deref()
    }

    pub(super) fn is_image(&self) -> bool {
        self.content_type.starts_with("image/")
    }

    /// URL 闭包的求值根，同时也是回写 store 时的规范形态：写回去的 name 是消毒过的短名，因此一次重排或删除就能洗掉被篡改的路径片段。
    pub(super) fn record(&self) -> Value {
        let mut map = serde_json::Map::new();
        map.insert("token".to_string(), Value::String(self.token.clone()));
        map.insert("name".to_string(), Value::String(self.name.clone()));
        map.insert(
            "content_type".to_string(),
            Value::String(self.content_type.clone()),
        );
        map.insert("size".to_string(), Value::from(self.size));
        if let Some(url) = &self.url {
            map.insert("url".to_string(), Value::String(url.clone()));
        }
        Value::Object(map)
    }
}

/// 一条被拒绝的描述符只保留可显示的短名与静态原因，token 与原值一律不外泄。
pub(super) enum FileEntry {
    Accepted(UploadedDescriptor),
    Rejected { name: String, reason: &'static str },
}

/// 本次渲染解析出的准入条件。`verify` 是应用自己的 token 签名校验，它只能收紧判定，替代不了结构检查。
#[derive(Clone, Default)]
pub(in crate::sdui::fields) struct FilePolicy {
    pub(super) token_prefix: Option<String>,
    pub(super) min_bytes: Option<u64>,
    pub(super) max_bytes: Option<u64>,
    pub(super) max_files: Option<usize>,
    pub(super) accepted_types: Vec<String>,
    pub(super) images_only: bool,
    pub(super) verify: Option<TokenCheck>,
    /// 没有 `verify` 时是否接受只过结构检查的 token。
    pub(super) unverified: bool,
    /// 只在设了 `verify` 时取值；缺 viewer 时 `verify` 无从判定，一律拒绝。
    pub(super) viewer: Option<Viewer>,
}

pub(super) fn entries(
    value: Option<&Value>,
    multiple: bool,
    policy: &FilePolicy,
) -> Vec<FileEntry> {
    let items: Vec<&Value> = match value {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(item) if item.is_object() => vec![item],
        _ => Vec::new(),
    };
    let items = if multiple {
        &items[..]
    } else {
        &items[..items.len().min(1)]
    };
    items.iter().map(|item| entry(item, policy)).collect()
}

/// 提交面判定，与渲染共用 `entry`，但不截断：渲染只看单文件字段的第一条，store 里多出的条目与非对象取值照样会被提交，因此在这里一并拒绝。
pub(super) fn violation(
    value: &Value,
    multiple: bool,
    policy: &FilePolicy,
) -> Option<&'static str> {
    let items: Vec<&Value> = match value {
        Value::Array(items) => items.iter().collect(),
        item => vec![item],
    };
    if !multiple && items.len() > 1 {
        return Some(INVALID);
    }
    if multiple && policy.max_files.is_some_and(|max| items.len() > max) {
        return Some(TOO_MANY);
    }
    items
        .into_iter()
        .find_map(|item| match entry(item, policy) {
            FileEntry::Rejected { reason, .. } => Some(reason),
            FileEntry::Accepted(_) => None,
        })
}

fn entry(item: &Value, policy: &FilePolicy) -> FileEntry {
    let Some(object) = item.as_object() else {
        return rejected(String::new(), INVALID);
    };
    let token = object
        .get("token")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let content_type = object
        .get("content_type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let label = display_name(name);
    let Some(size) = object.get("size").and_then(Value::as_u64) else {
        return rejected(label, INVALID);
    };
    let url = match object.get("url") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) if raw.is_empty() => None,
        Some(Value::String(raw)) if crate::sdui::url::is_safe_href(raw) => Some(raw.clone()),
        Some(_) => return rejected(label, INVALID),
    };
    if !crate::upload::safe_token(token) || name.is_empty() || !safe_content_type(content_type) {
        return rejected(label, INVALID);
    }
    if sealed_token(token)
        && crate::UploadTokenKey::metadata(token).is_none_or(|(signed_size, signed_type)| {
            signed_size != size || signed_type != content_type
        })
    {
        return rejected(label, INVALID);
    }
    if !issued(token, policy) {
        return rejected(label, INVALID);
    }
    if let Some(reason) = limit_violation(policy, content_type, &label, size) {
        return rejected(label, reason);
    }
    FileEntry::Accepted(UploadedDescriptor {
        token: token.to_string(),
        name: label,
        content_type: content_type.to_string(),
        size,
        url,
    })
}

/// 只有 token、没有描述符的取值（例如文档里的图片）的提交面判定。形状、前缀与验签同 `entry`；
/// 类型与体积只有带封条的 token 才签了进去，其余 token 的这两项由应用的验签回调把关。
/// 封条前一段是签进引用的对象名，按扩展名写的 accept 项用它匹配；引用不带扩展名时这类项不命中。
pub(in crate::sdui::fields) fn token_violation(
    token: &str,
    policy: &FilePolicy,
) -> Option<&'static str> {
    if !crate::upload::safe_token(token) || !issued(token, policy) {
        return Some(INVALID);
    }
    if !sealed_token(token) {
        return None;
    }
    let name = token.rsplit('/').nth(1).unwrap_or_default();
    match crate::UploadTokenKey::metadata(token) {
        Some((size, content_type)) => limit_violation(policy, &content_type, name, size),
        None => Some(INVALID),
    }
}

/// token 是否出自本应用：带签发前缀，并通过应用的验签或显式放行。
fn issued(token: &str, policy: &FilePolicy) -> bool {
    if policy
        .token_prefix
        .as_deref()
        .is_some_and(|prefix| !token.starts_with(prefix))
    {
        return false;
    }
    match &policy.verify {
        Some(verify) => policy
            .viewer
            .as_ref()
            .is_some_and(|viewer| verify(token, viewer)),
        None => policy.unverified,
    }
}

/// 类型与体积的准入；`name` 只用来匹配按扩展名写的 accept 项。
fn limit_violation(
    policy: &FilePolicy,
    content_type: &str,
    name: &str,
    size: u64,
) -> Option<&'static str> {
    if policy.images_only && !content_type.starts_with("image/") {
        return Some(UNSUPPORTED);
    }
    if !policy.accepted_types.is_empty()
        && !accept::matches_accept(&policy.accepted_types, content_type, name)
    {
        return Some(UNSUPPORTED);
    }
    if policy.max_bytes.is_some_and(|max| size > max) {
        return Some(TOO_LARGE);
    }
    if policy.min_bytes.is_some_and(|min| size < min) {
        return Some(TOO_SMALL);
    }
    None
}

fn rejected(name: String, reason: &'static str) -> FileEntry {
    FileEntry::Rejected { name, reason }
}

fn sealed_token(token: &str) -> bool {
    token
        .rsplit('/')
        .next()
        .is_some_and(|seal| seal.starts_with("m."))
}

fn safe_content_type(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    value.len() <= 255
        && value.bytes().all(|byte| byte.is_ascii_graphic())
        && value.matches('/').count() == 1
}

/// 只留最后一段并去掉控制字符：文件名是纯展示与 download 属性的取值，保留路径片段没有用处，却会把 `../` 一路带进下载文件名。
fn display_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .filter(|glyph| !glyph.is_control())
        .take(255)
        .collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "file".to_string()
    } else {
        cleaned
    }
}
