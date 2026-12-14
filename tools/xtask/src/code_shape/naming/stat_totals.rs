//! `stat --remote` 的汇总列与 `--json` 的 `total` 键取「快照段名加字段名」（`docs/maintainers/NAMING.md` 第 7 节），脚本按同一个词在节点快照里找到同一个值。
//! 列名读 `aggregate.rs` 的 `COLUMNS`，段与字段读 `NodeStat` 与各段结构体；`total` 只多出节点数、可达数与版本集合三个键。

pub(super) const AGGREGATE: &str = "crates/kxed/src/app/cli/stat/aggregate.rs";
pub(super) const SNAPSHOT: &str = "crates/kxed/src/protocol/http/stat.rs";
/// 标识节点的列，不是快照里的计数。
const IDENTITY: &[&str] = &["node", "pid", "version", "uptime_secs"];
/// 只在 `total` 里出现的汇总量。
const TOTAL_ONLY: &[&str] = &["node_count", "reachable", "versions"];
/// 字段名以 `online_` 开头、与 `is_online_local` 同词，已经说明了主语，键名不加段名。
const BARE_SEGMENTS: &[&str] = &["presence"];
const ROOT: &str = "NodeStat";

pub(super) fn repository_failures(names: &[String]) -> Vec<String> {
    if !names.iter().any(|name| name == AGGREGATE) {
        return Vec::new();
    }
    let root = crate::support::workspace_root();
    let read = |name: &str| std::fs::read_to_string(root.join(name));
    match (read(AGGREGATE), read(SNAPSHOT)) {
        (Ok(aggregate), Ok(snapshot)) => failures(&aggregate, &snapshot),
        (Err(error), _) => vec![format!("{AGGREGATE}:1: could not read the file: {error}")],
        (_, Err(error)) => vec![format!("{SNAPSHOT}:1: could not read the file: {error}")],
    }
}

pub(super) fn failures(aggregate: &str, snapshot: &str) -> Vec<String> {
    let lines: Vec<&str> = aggregate.lines().collect();
    let allowed = keys(snapshot);
    let columns = block(&lines, "const COLUMNS", "];");
    let mut failures = Vec::new();
    for (index, column) in &columns {
        if !IDENTITY.contains(&column.as_str()) && !allowed.contains(column) {
            failures.push(format!("{AGGREGATE}:{}: stat column `{column}` is not `<snapshot section>_<field>`, like `http_in_flight` for `http.in_flight` (docs/maintainers/NAMING.md section 7)", index + 1));
        }
    }
    for (index, key) in block(&lines, "\"total\": {", "},") {
        let counted = columns.iter().any(|(_, column)| *column == key);
        if !counted && !TOTAL_ONLY.contains(&key.as_str()) {
            failures.push(format!("{AGGREGATE}:{}: stat total key `{key}` is neither a table column nor one of {} (docs/maintainers/NAMING.md section 7)", index + 1, TOTAL_ONLY.join(", ")));
        }
    }
    failures
}

/// 从含 `start` 的行到含 `end` 的行之间，每行开头的字符串字面量：（0 起行号, 内容）。
fn block(lines: &[&str], start: &str, end: &str) -> Vec<(usize, String)> {
    let Some(first) = lines.iter().position(|line| line.contains(start)) else {
        return Vec::new();
    };
    lines
        .iter()
        .enumerate()
        .skip(first + 1)
        .take_while(|(_, line)| !line.trim().starts_with(end))
        .filter_map(|(index, line)| {
            let rest = line.trim().strip_prefix('"')?;
            Some((index, rest[..rest.find('"')?].to_owned()))
        })
        .collect()
}

/// `NodeStat` 每个结构体段的 `<段名>_<字段名>`，[`BARE_SEGMENTS`] 的段另收裸字段名。
fn keys(snapshot: &str) -> Vec<String> {
    let mut keys = Vec::new();
    for (segment, kind) in fields(snapshot, ROOT) {
        let kind = kind.strip_prefix("Option<").unwrap_or(&kind);
        let kind = kind.trim_end_matches('>');
        for (field, _) in fields(snapshot, kind) {
            keys.push(format!("{segment}_{field}"));
            if BARE_SEGMENTS.contains(&segment.as_str()) {
                keys.push(field);
            }
        }
    }
    keys
}

/// `struct <name> {` 块里的 `pub <字段>: <类型>,`。
fn fields(snapshot: &str, name: &str) -> Vec<(String, String)> {
    let header = format!(" struct {name} {{");
    snapshot
        .lines()
        .skip_while(|line| !line.contains(&header))
        .skip(1)
        .take_while(|line| line.trim() != "}")
        .filter_map(|line| {
            let (field, kind) = line.trim().strip_prefix("pub ")?.split_once(':')?;
            Some((
                field.to_owned(),
                kind.trim().trim_end_matches(',').to_owned(),
            ))
        })
        .collect()
}
