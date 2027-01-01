//! SPEC 指定 DESIGN 第 3 节的 `#[non_exhaustive]` 清单是唯一来源；与生产代码里带属性的公开类型逐名对齐，
//! 没带属性的公开错误枚举与 struct 必须列在「不加属性」一段，漏列或漏写属性都会让读者按清单误判能否穷尽 `match`。
//! 字段全部公开的 `pub struct *Config` 也要带属性，否则新增一个配置键就破坏跨 crate 的字面量构造。

use super::config_fields::{code, public_fields};
use super::{Tracked, read, sources};
use anyhow::Result;
use std::collections::BTreeSet;

pub const DESIGN: &str = "docs/concepts/DESIGN.md";
const OPENING: &str = "公开错误类型统一是 `#[non_exhaustive]`";
/// 带属性但不是错误的公开枚举，封闭性由各自合同说明，不进 DESIGN 清单；每个名字都要在源码里真实存在。
pub const EXEMPT: &[&str] = &[
    "ActionOutcome",
    "ActionPlacement",
    "ArgKind",
    "AuthActionKind",
    "AuthEvent",
    "AuthorizeReason",
    "CanonicalAuditActorKind",
    "Cell",
    "ChannelOutcome",
    "ClientKind",
    "CloseReason",
    "CodeSyntax",
    "CommandTier",
    "ConnectOutcome",
    "ControlKind",
    "DeadLetterKind",
    "DeadLetterPolicy",
    "DeliveryEventKind",
    "DeviceKind",
    "Effect",
    "EnvironmentOrigin",
    "ErrorOrigin",
    "EventDeliveryMode",
    "GrpcEventOutcome",
    "IdAlphabet",
    "IdFormat",
    "IdentityEvent",
    "JsonRpcEventOutcome",
    "LedgerDomainEvent",
    "LiveErrorKind",
    "LogFormat",
    "LogRotation",
    "MailAttachmentData",
    "McpAuditOutcome",
    "MountReason",
    "NotifyEventOutcome",
    "NshEventKind",
    "OtpFormat",
    "Output",
    "ProcedureKind",
    "ProcedureUsage",
    "RelayTarget",
    "RemountReason",
    "ResidentSettingRule",
    "ResourceErrorKind",
    "RichTextPreset",
    "RichTextTool",
    "RiskDecision",
    "RouteKind",
    "RuntimeDeliveryMode",
    "StateMachineEventKind",
    "TaskStoreLocality",
    "TimezoneOrigin",
    "TokenScope",
    "UnavailableCause",
    "WebhookEventKind",
];
/// 字段全部公开却刻意不带属性的 `*Config`，按（文件路径、类型名、理由）登记；该文件里必须真有这样一个类型，理由不能为空。
pub const CONFIG_EXEMPT: &[(&str, &str, &str)] = &[(
    "crates/plugins/src/livecell/fly/session/access/policies.rs",
    "AppAccessPolicyConfig",
    "策略生成函数的入参，不从配置加载；调用方用字面量逐项写明放行范围，新增字段时应当编译失败并重新确认",
)];
const ITEM: &str = "- ";
const LOOKAHEAD: usize = 12;

/// 源码里带 `#[non_exhaustive]` 的 `pub enum` 与 `pub struct` 名；`pub(crate)` 等受限可见性不算公开。
/// `unmarked` 是同一文件里没带属性、名字以 `Error` 或 `Err` 结尾的 `pub enum` 与 `pub struct`，按文件判定，别的 crate 的同名类型带属性不能替它过关。
/// `configs` 是没带属性、字段全部公开的 `pub struct *Config`，按（路径、名字、行号）逐个记下，不同文件的同名类型各报一次。
#[derive(Debug, Default)]
pub struct Marked {
    pub enums: BTreeSet<String>,
    pub structs: BTreeSet<String>,
    pub unmarked: BTreeSet<String>,
    pub configs: BTreeSet<(String, String, usize)>,
}

impl Marked {
    pub fn scan(&mut self, path: &str, source: &str) {
        let lines: Vec<&str> = source.lines().collect();
        let mut here = BTreeSet::new();
        for (index, line) in lines.iter().enumerate() {
            if line.trim() != "#[non_exhaustive]" {
                continue;
            }
            if let Some((kind, name)) = item(&lines[index + 1..]) {
                here.insert(name);
                match kind {
                    "enum" => self.enums.insert(name.to_owned()),
                    _ => self.structs.insert(name.to_owned()),
                };
            }
        }
        for (index, line) in lines.iter().enumerate() {
            let Some((kind, name)) = declared(line.trim()) else {
                continue;
            };
            if here.contains(name) {
                continue;
            }
            if is_error(name) {
                self.unmarked.insert(name.to_owned());
            }
            if kind == "struct" && name.ends_with("Config") && public_fields(&lines[index..]) {
                self.configs
                    .insert((path.to_owned(), name.to_owned(), index + 1));
            }
        }
    }

    fn contains(&self, name: &str) -> bool {
        self.enums.contains(name) || self.structs.contains(name)
    }
}

/// 跳过其余属性（含跨行属性）与注释，取紧随其后的 item；变体上的属性后面不是 item，返回 None。
fn item<'a>(lines: &[&'a str]) -> Option<(&'static str, &'a str)> {
    let mut in_attribute = false;
    for line in lines.iter().take(LOOKAHEAD).map(|line| code(line)) {
        if in_attribute {
            in_attribute = !line.ends_with(']');
            continue;
        }
        if line.starts_with("#[") {
            in_attribute = !line.ends_with(']');
            continue;
        }
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        return declared(line);
    }
    None
}

/// 以 `pub enum ` 或 `pub struct ` 开头的行声明的类型名。
fn declared(line: &str) -> Option<(&'static str, &str)> {
    let (kind, rest) = match line.strip_prefix("pub enum ") {
        Some(rest) => ("enum", rest),
        None => ("struct", line.strip_prefix("pub struct ")?),
    };
    let end = rest
        .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .unwrap_or(rest.len());
    (end > 0).then_some((kind, &rest[..end]))
}

fn is_error(name: &str) -> bool {
    name.ends_with("Error") || name.ends_with("Err")
}

/// 清单引导行所在行。引导行与紧随的列表列带属性的类型，其后的下一段与它的列表列刻意不加属性的类型。
#[derive(Debug)]
pub struct Listed {
    pub line: usize,
    pub marked: BTreeSet<String>,
    pub unmarked: BTreeSet<String>,
}

pub fn listed(design: &str) -> Option<Listed> {
    let lines: Vec<&str> = design.lines().collect();
    let index = lines.iter().position(|line| line.starts_with(OPENING))?;
    let (marked, rest) = block(&lines[index..]);
    let (unmarked, _) = block(rest);
    Some(Listed {
        line: index + 1,
        marked: type_names(&marked),
        unmarked: type_names(&unmarked),
    })
}

/// 第一个非空行与它后面的列表项，中间可以有空行；返回这一块的文字与其后的行。
fn block<'a>(lines: &'a [&'a str]) -> (String, &'a [&'a str]) {
    let start = lines
        .iter()
        .position(|line| !line.trim().is_empty())
        .unwrap_or(lines.len());
    let Some((lead, rest)) = lines[start..].split_first() else {
        return (String::new(), &[]);
    };
    let end = rest
        .iter()
        .position(|line| !(line.trim().is_empty() || line.starts_with(ITEM)))
        .unwrap_or(rest.len());
    let mut text = vec![*lead];
    text.extend(&rest[..end]);
    (text.join("\n"), &rest[end..])
}

fn type_names(text: &str) -> BTreeSet<String> {
    text.split('`')
        .skip(1)
        .step_by(2)
        .filter(|span| {
            span.starts_with(|character: char| character.is_ascii_uppercase())
                && span
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '_')
        })
        .map(str::to_owned)
        .collect()
}

pub fn check(design: &str, marked: &Marked) -> Vec<String> {
    let Some(listed) = listed(design) else {
        return vec![format!(
            "{DESIGN} has no paragraph starting with `{OPENING}`; update docs_check/non_exhaustive.rs to find the non_exhaustive list"
        )];
    };
    let at = format!("{DESIGN}:{}", listed.line);
    let mut failures = Vec::new();
    let errors = marked.structs.iter().filter(|name| is_error(name));
    for name in marked.enums.iter().chain(errors) {
        if !listed.marked.contains(name) && !EXEMPT.contains(&name.as_str()) {
            failures.push(format!("{at}: `{name}` is a public #[non_exhaustive] type but is missing from the list; add it, or exempt a non-error enum in docs_check/non_exhaustive.rs"));
        }
    }
    for name in &marked.unmarked {
        if !listed.unmarked.contains(name) {
            failures.push(format!("{at}: `{name}` is a public error type without #[non_exhaustive]; add the attribute, or list it in the paragraph of types left without it"));
        }
    }
    for name in &listed.marked {
        if !marked.contains(name) {
            failures.push(format!("{at}: `{name}` is listed as #[non_exhaustive] but no public type of that name carries the attribute"));
        }
    }
    for name in listed.unmarked.difference(&listed.marked) {
        if marked.contains(name) {
            failures.push(format!("{at}: `{name}` is listed as left without #[non_exhaustive] but its public type carries the attribute"));
        }
    }
    for name in EXEMPT {
        if !marked.enums.contains(*name) || listed.marked.contains(*name) {
            failures.push(format!("{at}: docs_check/non_exhaustive.rs exempts `{name}`, but it is not an unlisted public #[non_exhaustive] enum; drop the exemption"));
        }
    }
    failures.extend(check_configs(marked, CONFIG_EXEMPT));
    failures
}

pub fn check_configs(marked: &Marked, exempt: &[(&str, &str, &str)]) -> Vec<String> {
    let mut failures = Vec::new();
    for (path, name, line) in &marked.configs {
        if !exempt
            .iter()
            .any(|(at, exempted, _)| at == path && exempted == name)
        {
            failures.push(format!("{path}:{line}: `{name}` has only public fields but no #[non_exhaustive]; add the attribute and construct it through config loading or `Default` plus `with_*`, or exempt it with its path and a reason in CONFIG_EXEMPT of docs_check/non_exhaustive.rs"));
        }
    }
    for (at, name, reason) in exempt {
        if !marked
            .configs
            .iter()
            .any(|(path, found, _)| path == at && found == name)
        {
            failures.push(format!("docs_check/non_exhaustive.rs exempts `{name}` in {at} in CONFIG_EXEMPT, but that file has no public config struct of that name with only public fields lacking #[non_exhaustive]; drop the exemption"));
        }
        if reason.trim().is_empty() {
            failures.push(format!("docs_check/non_exhaustive.rs exempts `{name}` in {at} in CONFIG_EXEMPT without a reason; write why it stays without #[non_exhaustive]"));
        }
    }
    failures
}

pub fn run(root: &std::path::Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(DESIGN) {
        return Ok(Vec::new());
    }
    let mut marked = Marked::default();
    for path in tracked.files().filter(|path| sources::is_production(path)) {
        marked.scan(path, &read(root, path)?);
    }
    Ok(check(&read(root, DESIGN)?, &marked))
}
