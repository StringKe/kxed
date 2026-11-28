//! 读 `/metrics` 的 Prometheus 文本格式：`# HELP`、`# TYPE` 与样本行，按 family 归组。
//! 只认 kxed 自己渲染出的写法（一个 family 的样本紧跟它的 `# TYPE`），时间戳忽略。

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Counter,
    Gauge,
    Histogram,
    Summary,
    Untyped,
}

#[derive(Debug)]
pub(super) struct Family {
    pub(super) name: String,
    pub(super) kind: Kind,
    pub(super) help: String,
    pub(super) samples: Vec<Sample>,
}

pub(super) type Labels = Vec<(String, String)>;

#[derive(Debug)]
pub(super) struct Sample {
    /// 样本名去掉 family 名后的部分：`_bucket`、`_sum`、`_count` 或空。
    pub(super) suffix: &'static str,
    pub(super) labels: Labels,
    pub(super) value: f64,
}

/// 解析不了的行跳过：一行坏数据不能让整轮导出失败。
pub(super) fn parse(text: &str) -> Vec<Family> {
    let mut families: Vec<Family> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut current: Option<usize> = None;
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if let Some(comment) = line.strip_prefix('#') {
            let mut words = comment.trim_start().splitn(3, ' ');
            let (Some(tag), Some(name)) = (words.next(), words.next()) else {
                continue;
            };
            let rest = words.next().unwrap_or_default();
            let slot = family(&mut families, &mut index, name);
            match tag {
                "HELP" => families[slot].help = unescape(rest),
                "TYPE" => {
                    families[slot].kind = kind(rest.trim());
                    current = Some(slot);
                }
                _ => {}
            }
            continue;
        }
        let Some((name, labels, value)) = sample(line) else {
            continue;
        };
        let owner = current.filter(|&slot| belongs(&families[slot], name));
        let (slot, suffix) = match owner {
            Some(slot) => (slot, suffix_of(&families[slot].name, name)),
            None => (family(&mut families, &mut index, name), ""),
        };
        families[slot].samples.push(Sample {
            suffix,
            labels,
            value,
        });
    }
    families
}

fn family(families: &mut Vec<Family>, index: &mut HashMap<String, usize>, name: &str) -> usize {
    *index.entry(name.to_owned()).or_insert_with(|| {
        families.push(Family {
            name: name.to_owned(),
            kind: Kind::Untyped,
            help: String::new(),
            samples: Vec::new(),
        });
        families.len() - 1
    })
}

fn kind(text: &str) -> Kind {
    match text {
        "counter" => Kind::Counter,
        "gauge" => Kind::Gauge,
        "histogram" => Kind::Histogram,
        "summary" => Kind::Summary,
        _ => Kind::Untyped,
    }
}

fn belongs(family: &Family, sample: &str) -> bool {
    sample == family.name
        || matches!(family.kind, Kind::Histogram | Kind::Summary)
            && !suffix_of(&family.name, sample).is_empty()
}

fn suffix_of(family: &str, sample: &str) -> &'static str {
    let Some(rest) = sample.strip_prefix(family) else {
        return "";
    };
    ["_bucket", "_sum", "_count"]
        .into_iter()
        .find(|suffix| rest == *suffix)
        .unwrap_or("")
}

/// `name{a="1",b="x"} 3.5 [timestamp]`。
fn sample(line: &str) -> Option<(&str, Labels, f64)> {
    let name_end = line.find(['{', ' ', '\t'])?;
    let name = &line[..name_end];
    let mut rest = &line[name_end..];
    let mut labels = Vec::new();
    if let Some(body) = rest.strip_prefix('{') {
        let (parsed, after) = label_set(body)?;
        labels = parsed;
        rest = after;
    }
    let value = rest.split_whitespace().next()?.parse::<f64>().ok()?;
    Some((name, labels, value))
}

fn label_set(mut body: &str) -> Option<(Labels, &str)> {
    let mut labels = Vec::new();
    loop {
        body = body.trim_start_matches([' ', ',']);
        if let Some(after) = body.strip_prefix('}') {
            return Some((labels, after));
        }
        let (key, rest) = body.split_once('=')?;
        let mut value = String::new();
        let mut chars = rest.strip_prefix('"')?.char_indices();
        let end = loop {
            match chars.next()? {
                (at, '"') => break at,
                (_, '\\') => match chars.next()?.1 {
                    'n' => value.push('\n'),
                    other => value.push(other),
                },
                (_, other) => value.push(other),
            }
        };
        labels.push((key.trim().to_owned(), value));
        body = &rest[1 + end + 1..];
    }
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(next) = chars.next() {
        match (next, next == '\\') {
            (_, true) => match chars.next() {
                Some('n') => out.push('\n'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            },
            (other, false) => out.push(other),
        }
    }
    out
}
