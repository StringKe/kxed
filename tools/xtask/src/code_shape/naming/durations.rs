//! 整数时长与 Unix 时刻的公开字段与函数名只用 `_ms` 与 `_secs` 两种后缀（`docs/maintainers/NAMING.md` 第 7 节），不写 `_millis`、`_seconds`。
//! 只看类型里有整数的 `pub` 字段与函数返回值：`with_seconds()` 这类开关与 `whole_seconds` 这类校验不是时长；
//! 同文件 `"kxed_.._<名字>"` 指标的快照字段随指标名，Prometheus 的时长单位是 `_seconds`。

use super::identifier;
use super::types::production;

/// （旧后缀, 现行后缀）。
const SUFFIXES: &[(&str, &str)] = &[("_millis", "_ms"), ("_seconds", "_secs")];
const INTEGERS: &[&str] = &[
    "i8",
    "i16",
    "i32",
    "i64",
    "i128",
    "isize",
    "u8",
    "u16",
    "u32",
    "u64",
    "u128",
    "usize",
    "AtomicI32",
    "AtomicI64",
    "AtomicU32",
    "AtomicU64",
    "AtomicUsize",
];
/// 签名跨行时最多看这么多行。
const SIGNATURE_LINES: usize = 8;

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in production(lines) {
        let Some((item, kind)) = field(line).or_else(|| function(&lines[index..])) else {
            continue;
        };
        let Some((old, current)) = SUFFIXES.iter().find(|(old, _)| item.ends_with(old)) else {
            continue;
        };
        if !integer(&kind) || follows_metric(lines, item) {
            continue;
        }
        let renamed = format!("{}{current}", &item[..item.len() - old.len()]);
        failures.push(format!("{name}:{}: `{item}` is an integer duration or Unix time; name it `{renamed}`, only `_ms` and `_secs` are used (docs/maintainers/NAMING.md section 7)", index + 1));
    }
    failures
}

/// `pub <名字>: <类型>` 与 `pub(..) <名字>: <类型>`：（名字, 类型）。
fn field(line: &str) -> Option<(&str, String)> {
    let rest = visibility(line.trim_start())?;
    let item = identifier(rest);
    let kind = rest[item.len()..].strip_prefix(':')?;
    (!item.is_empty() && !kind.starts_with(':')).then(|| (item, kind.trim().to_owned()))
}

/// `fn <名字>(..) -> <类型>` 的名字与返回类型，签名可以跨行；没有返回类型时为空串。
fn function<'a>(lines: &[&'a str]) -> Option<(&'a str, String)> {
    let line = lines.first()?.trim_start();
    let line = visibility(line).unwrap_or(line);
    let rest = ["const ", "async ", "unsafe "]
        .iter()
        .fold(line, |rest, keyword| {
            rest.strip_prefix(keyword).unwrap_or(rest)
        });
    let item = identifier(rest.strip_prefix("fn ")?);
    let signature = lines
        .iter()
        .take(SIGNATURE_LINES)
        .map(|line| line.trim())
        .collect::<Vec<_>>()
        .join(" ");
    let head = &signature[..signature.find(['{', ';']).unwrap_or(signature.len())];
    let head = head.split(" where ").next().unwrap_or(head);
    let returned = head.rsplit_once("->").map_or("", |(_, kind)| kind.trim());
    Some((item, returned.to_owned()))
}

/// 去掉 `pub ` 或 `pub(..) ` 前缀；不是 `pub` 开头时为 `None`。
fn visibility(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("pub")?;
    if let Some(rest) = rest.strip_prefix(' ') {
        return Some(rest);
    }
    let rest = rest.strip_prefix('(')?;
    rest[rest.find(')')? + 1..].strip_prefix(' ')
}

fn integer(kind: &str) -> bool {
    kind.split(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .any(|word| INTEGERS.contains(&word))
}

/// 同文件有以 `_<名字>"` 结尾的 `"kxed_..` 指标名字面量。
fn follows_metric(lines: &[&str], item: &str) -> bool {
    let tail = format!("_{item}\"");
    lines.iter().any(|line| {
        line.match_indices("\"kxed_").any(|(at, _)| {
            line[at + 1..]
                .find('"')
                .is_some_and(|end| line[at..at + end + 2].ends_with(&tail))
        })
    })
}
