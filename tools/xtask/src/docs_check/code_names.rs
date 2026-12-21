//! 错误码是 `<域>_<情形>`：调用方看前缀知道来源、看末尾知道类别，域词与情形词都来自 docs/maintainers/NAMING.md 第 6 节，
//! 不带域的只有 `invalid_<物>` 与那里的白名单。收集 `with_code` 的实参与 `code()`、`*_code()` 函数体里的字面量和常量，
//! 常量先找本文件，再找全部生产源文件，跨文件共享的错误码常量同样受检。

use super::naming_exceptions::NAMING;
use super::{codes, read, sources, Tracked};
use crate::code_shape::naming::exceptions::ERROR_CODES;
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// 域词；多段域词与单段域词并列，按最长前缀匹配。
#[rustfmt::skip]
pub const DOMAINS: &[&str] = &[
    "auth", "authentication", "authorization", "batch_ingest", "cache", "channel", "client_meta", "cloudfront", "command", "component", "consensus", "cookies", "csrf", "database", "device", "device_lease", "dispatch", "dns", "event", "feature", "fly", "http", "http_client", "identity", "inspect", "ip", "ledger", "livecell", "mail", "maintenance", "mesh", "migration", "notify", "object_store", "otp", "password", "policy", "presence", "push", "rate_limit", "redis", "resident", "rollups", "rpc", "search", "seeder", "session", "settings", "signature", "site_mount", "spreadsheet", "task", "tenant", "topic", "totp", "webhook",
];
/// 情形词，写在 code 末尾；多段情形词按整段匹配。`no_<物>` 与 `un<动词>able` 是另外两种固定写法。
#[rustfmt::skip]
pub const SITUATIONS: &[&str] = &[
    "unavailable", "not_found", "not_registered", "not_declared", "not_leader", "not_started", "missing", "required", "taken", "mismatch", "too_large", "too_long", "too_short", "exceeded", "exhausted", "timeout", "conflict", "violation", "failed", "panic", "internal", "busy", "draining", "rate_limited", "closed", "cancelled", "interrupted", "superseded", "expired", "stale", "lagged", "lost", "denied", "forbidden", "rejected", "unsupported", "unconfirmed", "indeterminate", "unknown", "not_executed", "partially_admitted", "settled", "business",
];
/// HTTP 通用白名单。
#[rustfmt::skip]
pub const GENERAL: &[&str] = &[
    "not_found", "unauthorized", "forbidden", "conflict", "idempotency_conflict", "rate_limited", "validation_failed", "unsupported_media_type", "not_acceptable", "file_too_large", "too_many_fields", "busy", "source_busy", "maintenance", "closed", "peer_dead", "no_route", "too_large", "encode_failed", "app_error", "random_unavailable", "request_context_unavailable", "state_not_registered", "app_key_missing", "encrypt_failed", "decrypt_failed", "tenant_mismatch",
];
/// 账户白名单（auth、identity 与 Fly 共用）。
#[rustfmt::skip]
pub const ACCOUNT: &[&str] = &[
    "username_taken", "password_too_short", "account_referenced", "account_transaction_database_mismatch", "invalid_identity", "unauthenticated", "tenant_suspended", "identity_already_bound", "identity_retired", "account_erased_recently", "reopen_required", "last_identity_cannot_unbind", "last_manager_protected", "required_actions_pending", "recent_auth_required", "feature_disabled",
];
/// 事件式 WebSocket 白名单：客户端按 `reply` 与 `error` 帧里的 `error` 分支，这组码在 SPEC 第 5.2 节固定。
#[rustfmt::skip]
pub const SOCKET: &[&str] = &[
    "bad_body", "missing_topic", "not_subscribed", "unknown_event", "body_too_large", "ack_encode", "hook_timeout", "reply_too_large", "relay_not_allowed",
];
/// 命令白名单：`--json` 错误按退出类别给出的 code。
pub const COMMAND: &[&str] = &[
    "usage",
    "config",
    "unavailable",
    "error",
    "interrupted",
    "cancelled",
    "panic",
];
/// （末尾, 现行写法）：已淘汰的写法给出替换词。
const RETIRED: &[(&str, &str)] = &[
    ("_error", "`_failed`, or `_internal` for a defect"),
    ("_errors", "`_failed`"),
    ("_differs", "`_mismatch`"),
    ("_panicked", "`_panic`"),
];
const ACCOUNT_INPUT: &str = "invalid_password";
/// HTTP 5xx 的行业叫法，`http_client_server_error` 说的是上游返回了 server error，不是本域失败。
const SERVER_ERROR: &str = "_server_error";

/// （docs/maintainers/NAMING.md 第 6 节里以它开头的那一行, 这一行列出的词表）。
const LINES: &[(&str, &[&str])] = &[
    ("域词：", DOMAINS),
    ("情形词：", SITUATIONS),
    ("HTTP 通用白名单：", GENERAL),
    ("账户白名单", ACCOUNT),
    ("WebSocket 事件白名单：", SOCKET),
    ("命令白名单：", COMMAND),
];

/// 常量名到取值；不同文件的同名常量取值不同时全部保留，每个取值都受检。
pub type Constants = BTreeMap<String, BTreeSet<String>>;

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let files = tracked
        .files()
        .filter(|path| sources::is_production(path))
        .map(|path| read(root, path))
        .collect::<Result<Vec<String>>>()?;
    let shared = shared_constants(files.iter().map(String::as_str));
    let mut produced = BTreeSet::new();
    for source in &files {
        produced.extend(collect(source, &shared));
    }
    let mut failures = check(&produced);
    if tracked.is_file(NAMING) {
        failures.extend(listed(&read(root, NAMING)?));
    }
    Ok(failures)
}

/// NAMING 里每张词表那一行的行内代码与这里的常量逐词相同；带 `<` 的是 `no_<物>` 这类写法，不是词。
pub fn listed(naming: &str) -> Vec<String> {
    let mut failures = Vec::new();
    for (label, words) in LINES {
        let Some(line) = naming.lines().find(|line| line.starts_with(label)) else {
            failures.push(format!("{NAMING} has no line starting with `{label}`; it lists the words docs_check/code_names.rs checks error codes against"));
            continue;
        };
        let written: BTreeSet<&str> = line
            .split('`')
            .skip(1)
            .step_by(2)
            .filter(|word| !word.contains('<'))
            .map(|word| word.trim_start_matches('_'))
            .collect();
        let expected: BTreeSet<&str> = words.iter().copied().collect();
        for word in expected.difference(&written) {
            failures.push(format!("{NAMING}: `{word}` is checked by docs_check/code_names.rs but missing from the `{label}` line"));
        }
        for word in written.difference(&expected) {
            failures.push(format!(
                "{NAMING}: `{word}` on the `{label}` line is not in docs_check/code_names.rs"
            ));
        }
    }
    failures
}

/// 这些源文件生产代码里的 `&str` 常量。
pub fn shared_constants<'a>(sources: impl IntoIterator<Item = &'a str>) -> Constants {
    let mut shared = Constants::new();
    for source in sources {
        for (name, value) in constants(&codes::production(source)) {
            shared
                .entry(name.to_owned())
                .or_default()
                .insert(value.to_owned());
        }
    }
    shared
}

/// 一个文件里 `const NAME: &str = "value";` 的（名字, 值）。
fn constants(source: &str) -> BTreeMap<&str, &str> {
    let mut constants = BTreeMap::new();
    for line in source.lines() {
        let Some(rest) = line.trim_start().split_once("const ").map(|(_, rest)| rest) else {
            continue;
        };
        let Some((name, value)) = rest.split_once(": &str = \"") else {
            continue;
        };
        if let Some((value, _)) = value.split_once('"') {
            constants.insert(name.trim(), value);
        }
    }
    constants
}

/// `fn code(..)` 或 `fn <名>_code(..)` 且返回 `&'static str` 的函数体。
fn code_bodies(source: &str) -> Vec<&str> {
    let mut bodies = Vec::new();
    for (start, _) in source.match_indices("fn ") {
        let rest = &source[start + 3..];
        let name_end = rest.find('(').unwrap_or(0);
        let name = &rest[..name_end];
        if !(name == "code" || name.ends_with("_code")) || name.contains(char::is_whitespace) {
            continue;
        }
        let Some(open) = rest.find('{') else { continue };
        if !rest[..open].contains("-> &'static str") || rest[..open].contains(';') {
            continue;
        }
        let mut depth = 0usize;
        for (offset, character) in rest[open..].char_indices() {
            match character {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        bodies.push(&rest[open..open + offset]);
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    bodies
}

fn literal(rest: &str) -> Option<&str> {
    let code = sources::identifier(rest);
    let code_like = !code.is_empty()
        && rest[code.len()..].starts_with('"')
        && code.starts_with(|character: char| character.is_ascii_lowercase());
    code_like.then_some(code)
}

fn constant_name(text: &str) -> &str {
    let end = text
        .find(|character: char| {
            !(character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_')
        })
        .unwrap_or(text.len());
    &text[..end]
}

/// 一个源文件里产生的 code；常量先按本文件解析，本文件没有时取 `shared` 里的全部取值。
pub fn collect(source: &str, shared: &Constants) -> BTreeSet<String> {
    let production = codes::production(source);
    let local = constants(&production);
    let resolve = |name: &str| -> Vec<String> {
        match local.get(name) {
            Some(value) => vec![(*value).to_owned()],
            None => shared
                .get(name)
                .map(|values| values.iter().cloned().collect())
                .unwrap_or_default(),
        }
    };
    let mut found = BTreeSet::new();
    for rest in production.split("with_code(").skip(1) {
        let rest = rest.trim_start();
        if let Some(code) = rest.strip_prefix('"').and_then(literal) {
            found.insert(code.to_owned());
        } else {
            let path = rest
                .split(|character: char| {
                    !(character.is_ascii_alphanumeric() || character == '_' || character == ':')
                })
                .next()
                .unwrap_or_default();
            let last = path.rsplit("::").next().unwrap_or_default();
            found.extend(resolve(constant_name(last)));
        }
    }
    for body in code_bodies(&production) {
        let literals = body.split('"').skip(1).step_by(2);
        found.extend(
            literals
                .filter(|text| {
                    !text.is_empty()
                        && sources::identifier(text) == *text
                        && text.starts_with(|character: char| character.is_ascii_lowercase())
                })
                .map(str::to_owned),
        );
        let words: BTreeSet<&str> = body
            .split(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
            .filter(|word| !word.is_empty() && constant_name(word) == *word)
            .collect();
        for word in words {
            found.extend(resolve(word));
        }
    }
    found
}

/// `invalid_<物>` 的物以域词开头时属于那个域；账户表单的 `invalid_password` 与 `invalid_username` 成对，是字段输入。
fn names_a_domain(code: &str) -> bool {
    let thing = &code["invalid_".len()..];
    code != ACCOUNT_INPUT
        && DOMAINS
            .iter()
            .any(|domain| thing == *domain || thing.starts_with(&format!("{domain}_")))
}

/// 域之后的部分：`invalid`、`invalid_<物>`、`no_<物>`，或以情形词、`un<动词>able` 结尾。
fn ends_with_situation(rest: &str) -> bool {
    let last = rest.rsplit('_').next().unwrap_or(rest);
    let unable = last.len() > "unable".len() && last.starts_with("un") && last.ends_with("able");
    rest == "invalid"
        || rest.starts_with("invalid_")
        || rest.starts_with("no_")
        || unable
        || SITUATIONS
            .iter()
            .any(|situation| rest == *situation || rest.ends_with(&format!("_{situation}")))
}

pub fn check(produced: &BTreeSet<String>) -> Vec<String> {
    let mut failures = Vec::new();
    for code in produced {
        let listed = [GENERAL, ACCOUNT, SOCKET, COMMAND, ERROR_CODES]
            .iter()
            .any(|list| list.contains(&code.as_str()));
        if listed || code.ends_with(SERVER_ERROR) {
            continue;
        }
        if let Some((ending, current)) = RETIRED.iter().find(|(ending, _)| code.ends_with(ending)) {
            failures.push(format!("error code `{code}` ends with `{ending}`; end it with {current} (docs/maintainers/NAMING.md section 6)"));
            continue;
        }
        let domain = DOMAINS
            .iter()
            .filter(|domain| code.starts_with(&format!("{domain}_")))
            .max_by_key(|domain| domain.len());
        let problem = match domain {
            Some(domain) if !ends_with_situation(&code[domain.len() + 1..]) => {
                "does not end with a situation word"
            }
            None if !code.starts_with("invalid_") => {
                "has no domain prefix, is not `invalid_<thing>` and is not in a whitelist"
            }
            None if names_a_domain(code) => {
                "puts a domain word after `invalid_`; write `<domain>_invalid_<thing>`, or `<domain>_invalid` when the thing is the domain"
            }
            _ => continue,
        };
        failures.push(format!(
            "error code `{code}` {problem} (docs/maintainers/NAMING.md section 6)"
        ));
    }
    failures
}
