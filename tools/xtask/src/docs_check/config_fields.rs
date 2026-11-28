//! 判定一个 `pub struct` 声明的字段是否全部公开，供 `non_exhaustive.rs` 找出缺属性的 `*Config`。
//! 逐行启发式：brace struct 按行看字段，tuple struct 与单行 brace struct 只看声明所在行。

const LOOKAHEAD: usize = 12;

/// 从声明行起找到第一个 `{` 或 `(`（跳过泛型尖括号与 where 子句里的括号），至少有一个字段且每个字段都以 `pub ` 开头。
pub fn public_fields(lines: &[&str]) -> bool {
    let mut in_where = false;
    for (index, line) in lines.iter().take(LOOKAHEAD).enumerate() {
        let line = code(line);
        in_where |= line.starts_with("where") || line.contains(" where");
        let Some(open) = opening(line, in_where) else {
            if line.ends_with(';') {
                return false;
            }
            continue;
        };
        let rest = &line[open + 1..];
        return if line.as_bytes()[open] == b'(' || !rest.is_empty() {
            inline_fields_public(rest)
        } else {
            body_fields_public(&lines[index + 1..])
        };
    }
    false
}

/// 去掉行首尾空白与行尾 `//` 注释；引号内的 `//`（如属性里的 URL）不算注释。
pub fn code(line: &str) -> &str {
    let line = line.trim();
    let comment = line
        .match_indices("//")
        .map(|(at, _)| at)
        .find(|at| line[..*at].matches('"').count().is_multiple_of(2));
    comment.map_or(line, |at| line[..at].trim_end())
}

fn opening(line: &str, in_where: bool) -> Option<usize> {
    let mut depth = 0;
    for (at, character) in line.replace("->", "  ").char_indices() {
        match character {
            '<' => depth += 1,
            '>' => depth -= 1,
            '{' if depth == 0 => return Some(at),
            '(' if depth == 0 && !in_where => return Some(at),
            _ => {}
        }
    }
    None
}

/// 同一行里开括号之后到配对右括号为止的字段，按顶层逗号切分；右括号不在这一行时不判定。
fn inline_fields_public(rest: &str) -> bool {
    let rest = rest.replace("->", "  ");
    let (mut depth, mut start, mut fields) = (0, 0, Vec::new());
    for (at, character) in rest.char_indices() {
        match character {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' if depth == 0 => {
                fields.push(&rest[start..at]);
                let fields: Vec<&str> = fields
                    .iter()
                    .map(|field| field.trim())
                    .filter(|field| !field.is_empty())
                    .collect();
                return !fields.is_empty() && fields.iter().all(|field| field.starts_with("pub "));
            }
            ')' | ']' | '}' | '>' => depth -= 1,
            ',' if depth == 0 => {
                fields.push(&rest[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    false
}

/// brace struct 的体；`pub(crate)` 或私有字段让它不算全公开。
fn body_fields_public(body: &[&str]) -> bool {
    let (mut fields, mut depth, mut in_attribute) = (0, 0, false);
    for line in body.iter().map(|line| code(line)) {
        if in_attribute {
            in_attribute = !line.ends_with(']');
            continue;
        }
        if depth == 0 {
            if line == "}" {
                return fields > 0;
            }
            if line.starts_with("#[") {
                in_attribute = !line.ends_with(']');
                continue;
            }
            if line.is_empty() {
                continue;
            }
            if !line.starts_with("pub ") {
                return false;
            }
            fields += 1;
        }
        depth += nesting(line);
    }
    false
}

/// 跨行字段类型的括号深度变化，`->` 不算尖括号。
fn nesting(line: &str) -> i32 {
    line.replace("->", "")
        .chars()
        .map(|character| match character {
            '(' | '[' | '{' | '<' => 1,
            ')' | ']' | '}' | '>' => -1,
            _ => 0,
        })
        .sum()
}
