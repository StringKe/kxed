//! 文档用行内代码引用的 `<namespace>.<key>` 必须是真实的配置键，写错的键会让照抄的用户在预检与启动时失败。
//! 定义来源是 CONFIGURATION 与 crate 目录下 Markdown 的键表，以及生产代码 `const NAMESPACE` 给出的 section 名；
//! 教程里的表格是引用不是定义，不进参考集。

use super::markdown::{outline, Table};
use super::{read, sources, Tracked};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

const CONFIGURATION: &str = "docs/reference/CONFIGURATION.md";
const CONTRACT_ROOTS: &[&str] = &["crates/"];
const NAMESPACE: &str = "const NAMESPACE: &'static str = \"";
const EXTENSIONS: &[&str] = &[
    "css", "js", "json", "md", "rs", "sqlite", "toml", "ts", "yaml", "yml",
];
/// 与配置键同形的 API 名与 wire 消息名，不是配置键。
pub const NOT_CONFIG_KEYS: &[&str] = &[
    "auth.eval_error",
    "auth.login",
    "auth.login_two_factor",
    "device.lease.taken",
    "event.handle",
    "fabric.tell",
    "presence.evict_generation",
    "presence.evict_node",
    "presence.page",
    "presence.site",
    "rpc.docs.search",
    "rpc.orders.create",
    "server.url",
    "session.current",
];

pub struct Keys {
    roots: BTreeSet<String>,
    known: BTreeSet<String>,
}

impl Keys {
    /// 只有根落在键表里的引用才核对，其他点号文本（类型路径、文件名）不受影响。
    pub fn new(
        documented: impl IntoIterator<Item = String>,
        namespaces: impl IntoIterator<Item = String>,
    ) -> Self {
        let documented: BTreeSet<String> =
            documented.into_iter().map(|key| normalized(&key)).collect();
        let roots = documented
            .iter()
            .filter(|key| key.contains('.'))
            .filter_map(|key| key.split('.').next())
            .map(str::to_owned)
            .collect();
        let mut known = documented;
        known.extend(namespaces);
        Self { roots, known }
    }

    fn covers(&self, candidate: &str) -> bool {
        self.known.iter().any(|key| covers(key, candidate))
    }
}

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut namespaces = Vec::new();
    for path in tracked.files().filter(|path| sources::is_production(path)) {
        namespaces.extend(namespaces_in(&read(root, path)?));
    }
    let mut documents = Vec::new();
    for document in tracked
        .markdown()
        .filter(|document| !super::patch_retirement::is_history(document))
    {
        documents.push((document, read(root, document)?));
    }
    let listed = documents
        .iter()
        .filter(|(document, _)| is_reference(document))
        .flat_map(|(_, source)| documented(source));
    let keys = Keys::new(listed.collect::<Vec<_>>(), namespaces);
    Ok(documents
        .iter()
        .flat_map(|(document, source)| check(document, source, &keys))
        .collect())
}

pub fn is_reference(document: &str) -> bool {
    document == CONFIGURATION || CONTRACT_ROOTS.iter().any(|root| document.starts_with(root))
}

/// 表头首格含 `key` 或「键」的表格第一列里的键。
pub fn documented(source: &str) -> Vec<String> {
    let is_key_table = |table: &&Table| {
        table.head.first().is_some_and(|cell| {
            cell.text.to_lowercase().contains("key") || cell.text.contains('键')
        })
    };
    let tables = outline(source).tables;
    let rows = tables
        .iter()
        .filter(is_key_table)
        .flat_map(|table| table.rows.iter());
    rows.filter_map(|row| row.cells.first())
        .flat_map(|cell| cell.code.iter().cloned())
        .collect()
}

pub fn namespaces_in(source: &str) -> Vec<String> {
    let found = source
        .match_indices(NAMESPACE)
        .filter_map(|(at, _)| source[at + NAMESPACE.len()..].split('"').next());
    found.map(str::to_owned).collect()
}

pub fn check(document: &str, source: &str, keys: &Keys) -> Vec<String> {
    let mut failures = Vec::new();
    for (line, code) in outline(source).inline_code {
        let candidate = normalized(&code);
        if !is_key_shaped(&candidate) || NOT_CONFIG_KEYS.contains(&candidate.as_str()) {
            continue;
        }
        let root = candidate.split('.').next().unwrap_or_default();
        let extension = candidate.rsplit('.').next().unwrap_or_default();
        if keys.roots.contains(root) && !EXTENSIONS.contains(&extension) && !keys.covers(&candidate)
        {
            failures.push(format!("{document}:{line}: `{code}` reads as a config key, but no key table in {CONFIGURATION} or a crate README lists it and no ConfigSection uses it as NAMESPACE; correct the key, document it, or add it to NOT_CONFIG_KEYS in config_keys.rs when it is not a config key"));
        }
    }
    failures
}

/// 去掉 `mounts[*]`、`mounts[]` 这类下标，数组元素的字段按普通子键比对。
pub fn normalized(key: &str) -> String {
    let mut text = String::with_capacity(key.len());
    let mut depth = 0usize;
    for character in key.chars() {
        match character {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => text.push(character),
            _ => {}
        }
    }
    text
}

fn is_key_shaped(text: &str) -> bool {
    let mut parts = text.split('.');
    let first = parts.next().unwrap_or_default();
    let segment = |part: &str| {
        let bare = part.strip_suffix('*').unwrap_or(part);
        let placeholder = part.len() > 2 && part.starts_with('<') && part.ends_with('>');
        placeholder
            || bare.chars().all(|character| {
                character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
            })
    };
    first.starts_with(|character: char| character.is_ascii_lowercase())
        && segment(first)
        && text.contains('.')
        && parts.all(|part| !part.is_empty() && segment(part))
}

/// `known` 的段：`<name>` 匹配任意一段，以 `*` 结尾时按前缀匹配其余部分；`candidate` 可以是已知键的段前缀。
fn covers(known: &str, candidate: &str) -> bool {
    let declared: Vec<&str> = known.split('.').collect();
    for (index, part) in candidate.split('.').enumerate() {
        let Some(slot) = declared.get(index) else {
            return part == "*" && index == declared.len();
        };
        if let Some(prefix) = part.strip_suffix('*') {
            return slot.starts_with(prefix) || slot.starts_with('<') || slot.ends_with('*');
        }
        if let Some(prefix) = slot.strip_suffix('*') {
            return part.starts_with(prefix);
        }
        if !(slot.starts_with('<') || part.starts_with('<') || *slot == part) {
            return false;
        }
    }
    true
}
