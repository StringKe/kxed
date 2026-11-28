use super::css_calc;
use std::path::Path;

/// Livecell、SDUI 与 Fly 的组件 CSS 只读设计 token，字面量会让同一行控件高度错位、动效时长各自漂移（plugins/livecell/sdui/docs/SDUI.md#设计系统）。
const SCOPES: &[&str] = &[
    "plugins/livecell/engine/assets/",
    "plugins/livecell/sdui/assets/",
    "plugins/livecell/fly/assets/",
    "examples/fly-tenant/",
];
/// token 与关键帧的唯一来源，字面量只允许出现在这两份里。
const SOURCES: &[&str] = &[
    "plugins/livecell/engine/assets/tokens.css",
    "plugins/livecell/engine/assets/motion.css",
];
const VENDOR: &str = "/assets/vendor/";
const HEIGHTS: &[&str] = &[
    "height",
    "min-height",
    "max-height",
    "block-size",
    "min-block-size",
    "max-block-size",
];
const SPACING: &[&str] = &[
    "margin",
    "padding",
    "gap",
    "row-gap",
    "column-gap",
    "inset",
    "top",
    "right",
    "bottom",
    "left",
];
const WIDTHS: &[&str] = &[
    "width",
    "min-width",
    "max-width",
    "inline-size",
    "min-inline-size",
    "max-inline-size",
];
const TIMING: &[&str] = &["transition", "animation"];
/// 光学对齐的位移随图标与字号 token 变化，写成字面量后改 token 不会跟着变；`transform-origin` 不是位移。
const OFFSETS: &[&str] = &["transform", "translate", "vertical-align"];
/// `--kxed-space-half` 到 `--kxed-space-8` 的取值，单位 rem。
const SPACE_LADDER: &[f64] = &[0.125, 0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0];
/// 宽度与自定义属性里小于阶梯顶端（4rem）的 rem 是勾、轨道、图标这类控件几何，要读 tokens.css；
/// 达到它的是面板、浮层与列的容器宽度，按版式直接写。
const GEOMETRY_CEILING: f64 = 4.0;
/// 组件内同一叠放上下文里的局部次序可以写 0 到 9；跨组件的层级只用 `--kxed-z-*`。
const LOCAL_LAYERS: std::ops::RangeInclusive<i64> = 0..=9;

pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    let Some(name) = path.to_str() else {
        return Vec::new();
    };
    if !name.ends_with(".css")
        || !(SCOPES.iter().any(|scope| name.starts_with(scope))
            || name
                .strip_prefix("examples/")
                .and_then(|rest| rest.split_once('/'))
                .is_some_and(|(example, _)| example.starts_with("livecell-")))
        || SOURCES.contains(&name)
        || name.contains(VENDOR)
    {
        return Vec::new();
    }
    let mut failures = Vec::new();
    let mut in_comment = false;
    for (index, line) in lines.iter().enumerate() {
        let code = strip_comments(line, &mut in_comment);
        for problem in line_problems(&code) {
            failures.push(format!("{name}:{}: {problem}", index + 1));
        }
    }
    failures
}

/// 一行去掉注释后的全部问题；声明按 `{`、`}`、`;` 切开，选择器里的 `:hover` 不会被当成声明。
pub(super) fn line_problems(code: &str) -> Vec<String> {
    let mut problems = Vec::new();
    if code.contains("@keyframes") {
        problems.push("defines @keyframes; reuse kxed-fade, kxed-zoom, kxed-slide, kxed-pulse, kxed-spin or kxed-stripes from engine/assets/motion.css".to_owned());
    }
    for declaration in code.split(['{', '}', ';']) {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let property = property.trim().to_ascii_lowercase();
        if !is_property(&property) {
            continue;
        }
        problems.extend(declaration_problems(&property, value.trim()));
    }
    problems
}

fn declaration_problems(property: &str, value: &str) -> Vec<String> {
    let mut problems = Vec::new();
    if has_hex_color(value) {
        problems.push(format!(
            "`{property}` uses a hex color; use a semantic --kxed-* color token"
        ));
    }
    if let Some(token) = css_calc::mixed_unitless(value) {
        problems.push(format!("`{property}` adds or subtracts unitless {token} and a length inside calc, which drops the whole declaration; use --kxed-line-box-* or multiply by a font size first"));
    }
    if (property.starts_with("--") || WIDTHS.contains(&property))
        && rem_literals(value)
            .iter()
            .any(|amount| *amount != 0.0 && amount.abs() < GEOMETRY_CEILING && !on_ladder(*amount))
    {
        problems.push(format!("`{property}` uses a rem size below 4rem outside the --kxed-space-* ladder; add a component token to tokens.css"));
    }
    if property.starts_with("--") {
        return problems;
    }
    if HEIGHTS.contains(&property) && !rem_literals(value).is_empty() {
        problems.push(format!("`{property}` uses a literal rem height; use --kxed-control-height-*, --kxed-row-height-* or another size token"));
    }
    if (HEIGHTS.contains(&property) || WIDTHS.contains(&property)) && has_em_literal(value) {
        problems.push(format!("`{property}` uses an em size; use --kxed-icon-size-* or a component token in tokens.css"));
    }
    if is_spacing(property) && rem_literals(value).iter().any(|amount| *amount != 0.0) {
        problems.push(format!(
            "`{property}` uses a literal rem spacing; use var(--kxed-space-*), negated with calc(-1 * ..)"
        ));
    }
    if OFFSETS.contains(&property)
        && (rem_literals(value).iter().any(|amount| *amount != 0.0) || has_em_literal(value))
    {
        problems.push(format!("`{property}` uses a literal rem or em offset; read var(--kxed-space-*) or a component token in tokens.css"));
    }
    if property == "font-size" && has_size_literal(value) {
        problems.push(
            "`font-size` uses a literal size; use --kxed-font-size-* or a component type token"
                .to_owned(),
        );
    }
    if is_timing(property) && has_time_literal(value) {
        problems.push(format!("`{property}` uses a literal duration; use --kxed-duration-*, --kxed-delay-* or --kxed-loop-*"));
    }
    if property == "z-index" {
        if let Ok(layer) = value.trim_end_matches("!important").trim().parse::<i64>() {
            if !LOCAL_LAYERS.contains(&layer) {
                problems.push("`z-index` uses a layer number; use --kxed-z-*".to_owned());
            }
        }
    }
    problems
}

pub(super) fn strip_comments(line: &str, in_comment: &mut bool) -> String {
    let mut code = String::new();
    let mut rest = line;
    loop {
        if *in_comment {
            match rest.find("*/") {
                Some(end) => {
                    rest = &rest[end + 2..];
                    *in_comment = false;
                }
                None => return code,
            }
        } else {
            match rest.find("/*") {
                Some(start) => {
                    code.push_str(&rest[..start]);
                    rest = &rest[start + 2..];
                    *in_comment = true;
                }
                None => {
                    code.push_str(rest);
                    return code;
                }
            }
        }
    }
}

fn is_property(property: &str) -> bool {
    property.starts_with(|character: char| character.is_ascii_lowercase() || character == '-')
        && property.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
        })
        && !property.ends_with('-')
}

fn on_ladder(amount: f64) -> bool {
    SPACE_LADDER
        .iter()
        .any(|step| (step - amount.abs()).abs() < 1e-9)
}

fn is_spacing(property: &str) -> bool {
    SPACING.iter().any(|family| {
        property == *family
            || property
                .strip_prefix(family)
                .is_some_and(|rest| rest.starts_with('-'))
    })
}

fn is_timing(property: &str) -> bool {
    TIMING.iter().any(|family| {
        property == *family
            || property
                .strip_prefix(family)
                .is_some_and(|rest| rest == "-duration" || rest == "-delay")
    })
}

/// 值里全部 `<数字>rem` 的数值，带符号；`var(--kxed-space-4)` 这类引用不含字面量。
pub(super) fn rem_literals(value: &str) -> Vec<f64> {
    let bytes = value.as_bytes();
    value
        .match_indices("rem")
        .filter(|(at, _)| {
            bytes
                .get(at + 3)
                .is_none_or(|next| !(next.is_ascii_alphanumeric() || *next == b'-'))
        })
        .filter_map(|(at, _)| {
            let start = value[..at]
                .char_indices()
                .rev()
                .take_while(|(_, character)| character.is_ascii_digit() || *character == '.')
                .last()
                .map_or(at, |(position, _)| position);
            let digits = &value[start..at];
            let amount = digits.parse::<f64>().ok()?;
            let negative = value[..start].ends_with('-')
                && !value[..start - 1].ends_with(|character: char| {
                    character.is_ascii_alphanumeric() || character == '-'
                });
            Some(if negative { -amount } else { amount })
        })
        .collect()
}

/// 非零的 `<数字>em`；`rem` 的 `em` 前面是字母，不算。
pub(super) fn has_em_literal(value: &str) -> bool {
    let bytes = value.as_bytes();
    value.match_indices("em").any(|(at, _)| {
        let bounded = bytes
            .get(at + 2)
            .is_none_or(|next| !(next.is_ascii_alphanumeric() || *next == b'-'));
        let digits = value[..at]
            .chars()
            .rev()
            .take_while(|character| character.is_ascii_digit() || *character == '.')
            .count();
        let start = at - digits;
        let before = &value[..start];
        let standalone = match before.chars().last() {
            None => true,
            Some('-') => !before[..before.len() - 1]
                .ends_with(|character: char| character.is_ascii_alphanumeric() || character == '-'),
            Some(character) => !(character.is_ascii_alphanumeric() || character == '_'),
        };
        bounded
            && digits > 0
            && standalone
            && value[start..at]
                .parse::<f64>()
                .is_ok_and(|amount| amount != 0.0)
    })
}

/// 去掉 `--kxed-font-size-2xl` 这类自定义属性名后仍有非零数字：rem、em、px、百分比与 calc 里的倍数都算字面量。
pub(super) fn has_size_literal(value: &str) -> bool {
    let mut outside = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find("--") {
        outside.push_str(&rest[..at]);
        let name = rest[at + 2..]
            .find(|character: char| !(character.is_ascii_alphanumeric() || character == '-'))
            .map_or(rest.len(), |end| at + 2 + end);
        outside.push(' ');
        rest = &rest[name..];
    }
    outside.push_str(rest);
    outside
        .split(|character: char| !(character.is_ascii_digit() || character == '.'))
        .filter_map(|number| number.parse::<f64>().ok())
        .any(|number| number != 0.0)
}

/// 非零的 `<数字>s` 或 `<数字>ms`；`0s` 是「立即」，不是时长取值。
pub(super) fn has_time_literal(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let starts_number = (bytes[index].is_ascii_digit() || bytes[index] == b'.')
            && (index == 0
                || !(bytes[index - 1].is_ascii_alphanumeric()
                    || bytes[index - 1] == b'-'
                    || bytes[index - 1] == b'.'));
        if !starts_number {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && (bytes[index].is_ascii_digit() || bytes[index] == b'.') {
            index += 1;
        }
        let unit_end = if value[index..].starts_with("ms") {
            index + 2
        } else if value[index..].starts_with('s') {
            index + 1
        } else {
            continue;
        };
        let bounded = bytes
            .get(unit_end)
            .is_none_or(|next| !(next.is_ascii_alphanumeric() || *next == b'-'));
        let nonzero = value[start..index]
            .parse::<f64>()
            .is_ok_and(|amount| amount != 0.0);
        if bounded && nonzero {
            return true;
        }
        index = unit_end;
    }
    false
}

pub(super) fn has_hex_color(value: &str) -> bool {
    value.match_indices('#').any(|(at, _)| {
        let digits = value[at + 1..]
            .chars()
            .take_while(char::is_ascii_hexdigit)
            .count();
        let bounded = value[at + 1 + digits..]
            .chars()
            .next()
            .is_none_or(|next| !(next.is_ascii_alphanumeric() || next == '-' || next == '_'));
        matches!(digits, 3 | 4 | 6 | 8) && bounded
    })
}
