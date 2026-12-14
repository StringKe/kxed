//! 同一个配置项只有一种 setter 写法：同一个 impl 里不能既有返回 `Self` 或 `Result<Self, _>` 的公开 `x(self, ..)` 又有 `with_x(self, ..)`，
//! 有裸名 `x` 时收闭包的变体写 `x_with` 不写 `x_using`；`*Plugin`、`*Options`、`*Service`、`*Store` 与 `*Guard` 的 inherent impl 里消耗 `self`
//! 的配置项只写 `with_x`，登记业务组件的动词见例外；收 `&self` 又不返回 `Self` 的 `with_x` 是包装或转换，不是 setter，要写动词，消耗 `self` 的 setter 不用 `wrap_`、`append_` 前缀；收 `IntoClosure<bool>` 的开关以 `_if` 结尾，由闭包算出的状态词除外；SDUI 与 Fly 组件的开关不收裸 `bool`、无参开关不以 `show_`、`hide_` 开头，有 `visible` 的 impl 同时有 `hidden_if`。适用范围见 `docs/maintainers/NAMING.md` 第 3 节；同名 getter 不返回 `Self`，不算第二种写法。

use super::exceptions::PLUGIN_REGISTRATIONS;
use super::identifier;
use super::switches::Switches;
use super::types::production;
use std::collections::BTreeMap;

const PUBLIC: &[&str] = &["pub fn ", "pub const fn "];
const PREFIX: &str = "with_";
const NEGATED: &str = "without_";
const USING: &str = "_using";
/// 这些后缀的类型是 plugin、service、存储、按次传入的选项包与权限守卫。
const WITH_ONLY: &[&str] = &["Plugin", "Options", "Service", "Store", "Guard"];
/// 失败构造器 `with_x(l)?` 也是 setter，返回 `Result<Self, _>`。
const RETURNS: &[&str] = &["-> Self", "Result<Self"];
/// 作用域访问把借用交给的闭包参数。
const SCOPED: &[&str] = &["FnOnce(", "FnMut(", "Fn("];
/// 签名跨行时最多看这么多行找返回类型。
const SIGNATURE_LINES: usize = 6;
/// 带 `where` 的 impl 头跨行时最多看这么多行找 `{`。
const IMPL_LINES: usize = 12;
const CONDITION: &str = "IntoClosure<bool>";
const CONDITIONAL: &str = "_if";
/// 由闭包算出的状态值，不是打开或关掉一项行为的开关，例如 `visible(Closure)`。
pub(crate) const STATES: &[&str] = &[
    "visible",
    "authorize",
    "checked",
    "loading",
    "has_more",
    "stale",
    "expanded",
    "open",
    "spinning",
    "saved",
];
/// `&self` 上包装与转换的动词，不作 setter 前缀。
const WRAPPERS: &[&str] = &["wrap_", "append_"];

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    let mut setters: BTreeMap<&str, usize> = BTreeMap::new();
    let mut owner: Option<String> = None;
    let mut switches = Switches::new(name);
    for (index, line) in production(lines) {
        let trimmed = line.trim_start();
        if let Some(header) = impl_header(&lines[index..], trimmed) {
            switches.begin_impl();
            setters.clear();
            owner = impl_owner(&header).map(str::to_owned);
            continue;
        }
        if let Some(wrapper) = borrowing_with(lines, index, trimmed, owner.as_deref()) {
            let path = owner
                .as_deref()
                .map(|owner| format!("{owner}::"))
                .unwrap_or_default();
            failures.push(format!("{name}:{}: `{path}{wrapper}` borrows self and does not return Self, so it is not a setter; `with_` is only for setters, name the wrapper or conversion with a verb such as `wrap_x` or `append_x`", index + 1));
        }
        let Some(setter) = setter(lines, index, trimmed) else {
            continue;
        };
        let signature = signature(lines, index);
        switches.setter(index + 1, owner.as_deref(), setter, &signature);
        if takes_condition(&signature)
            && !setter.ends_with(CONDITIONAL)
            && !STATES.contains(&setter)
        {
            failures.push(format!("{name}:{}: `{setter}` takes an `IntoClosure<bool>` condition; write the switch as `{setter}()` plus `{setter}_if(..)`, or `without_x()` plus `without_x_if(..)` when it turns off a default, or register a computed state word in setters::STATES", index + 1));
        }
        if WRAPPERS.iter().any(|prefix| setter.starts_with(prefix)) {
            failures.push(format!("{name}:{}: `{setter}` consumes self and returns Self, so it is a setter; `wrap_` and `append_` name wrappers and conversions on `&self`, name the setter after the state it sets", index + 1));
        }
        if let Some(owner) = owner.as_deref().filter(|owner| is_with_only(owner, setter)) {
            failures.push(format!("{name}:{}: `{owner}::{setter}` configures a plugin, service, store, options value or guard; name it `with_{setter}`, or register a component-declaring verb in exceptions::PLUGIN_REGISTRATIONS", index + 1));
        }
        let other = match setter.strip_prefix(PREFIX) {
            Some(bare) => bare.to_owned(),
            None => format!("{PREFIX}{setter}"),
        };
        if let Some(line) = setters.get(other.as_str()) {
            failures.push(format!("{name}:{}: `{setter}` and `{other}` (line {line}) set the same option; keep one setter, bare in fluent DSL and components, `with_` in plugins, services, options and query values", index + 1));
        }
        let bare = setter.strip_suffix(USING).unwrap_or(setter);
        let using = format!("{bare}{USING}");
        let paired = if bare == setter { using.as_str() } else { bare };
        if let Some(line) = setters.get(paired) {
            failures.push(format!("{name}:{}: `{setter}` and `{paired}` (line {line}) are one operation with and without a closure; name the closure variant `{bare}_with`", index + 1));
        }
        setters.insert(setter, index + 1);
    }
    failures.extend(switches.finish());
    failures
}

fn is_with_only(owner: &str, setter: &str) -> bool {
    WITH_ONLY.iter().any(|suffix| owner.ends_with(suffix))
        && !setter.starts_with(PREFIX)
        && !setter.starts_with(NEGATED)
        && !PLUGIN_REGISTRATIONS.contains(&setter)
}

/// 从 `impl` 行到 `{` 之前的 impl 头，`where` 子句可以跨行；以 `,` 结尾的 `impl Fn(..)` 是参数，不是 impl 头。
fn impl_header(following: &[&str], trimmed: &str) -> Option<String> {
    let opens = trimmed.starts_with("impl<") || trimmed.starts_with("impl ");
    let line_end = trimmed.trim_end();
    if !opens || line_end.ends_with(',') || line_end.ends_with(';') {
        return None;
    }
    let mut header = String::new();
    for line in following.iter().take(IMPL_LINES) {
        let line = line.trim();
        if let Some((before, _)) = line.split_once('{') {
            header.push_str(before);
            return Some(header);
        }
        header.push_str(line);
        header.push(' ');
    }
    None
}

/// inherent impl 的类型名；`impl Trait for Type` 返回 None。
fn impl_owner(header: &str) -> Option<&str> {
    let rest = header.strip_prefix("impl")?;
    let rest = match rest.strip_prefix('<') {
        Some(generics) => after_generics(generics)?,
        None => rest,
    };
    if rest.contains(" for ") {
        return None;
    }
    let owner = identifier(rest.trim_start());
    (!owner.is_empty()).then_some(owner)
}

/// `rest` 从 `impl<` 之后开始，返回配对的 `>` 之后的部分。
fn after_generics(rest: &str) -> Option<&str> {
    let mut depth = 1_usize;
    for (index, character) in rest.char_indices() {
        match character {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    return rest.get(index + 1..);
                }
            }
            _ => {}
        }
    }
    None
}

/// 公开的、以 `self` 或 `mut self` 为 receiver 并返回 `Self` 或 `Result<Self, _>` 的方法名。
fn setter<'a>(lines: &[&str], index: usize, trimmed: &'a str) -> Option<&'a str> {
    let rest = PUBLIC
        .iter()
        .find_map(|prefix| trimmed.strip_prefix(prefix))?;
    let function = identifier(rest);
    let signature = signature(lines, index);
    let parameters = signature.split_once('(')?.1.trim_start();
    let consumes = parameters.starts_with("self") || parameters.starts_with("mut self");
    let header = signature.split('{').next().unwrap_or_default();
    let returns_self = RETURNS.iter().any(|shape| header.contains(shape));
    (!function.is_empty() && consumes && returns_self).then_some(function)
}

/// 公开的、以 `&self` 或 `&mut self` 为 receiver、返回值不是 `Self` 也不是所在类型的 `with_x`。
/// 把借用交给闭包的作用域访问（std `LocalKey::with` 的写法）不算。
fn borrowing_with<'a>(
    lines: &[&str],
    index: usize,
    trimmed: &'a str,
    owner: Option<&str>,
) -> Option<&'a str> {
    let rest = PUBLIC
        .iter()
        .find_map(|prefix| trimmed.strip_prefix(prefix))?;
    let function = identifier(rest);
    if !function.starts_with(PREFIX) {
        return None;
    }
    let signature = signature(lines, index);
    let parameters = signature.split_once('(')?.1.trim_start();
    let borrows = parameters.starts_with("&self") || parameters.starts_with("&mut self");
    let header = signature.split('{').next().unwrap_or_default();
    let returned = header
        .rsplit_once("->")
        .map_or("", |(_, returned)| returned.trim());
    let returns_self =
        returned.contains("Self") || owner.is_some_and(|owner| identifier(returned) == owner);
    let scoped = SCOPED.iter().any(|closure| header.contains(closure));
    (borrows && !returns_self && !scoped).then_some(function)
}

/// 紧跟 receiver 的第一个参数收 `IntoClosure<bool>`，`impl` 前可以带 `$crate::` 这类路径。
pub(super) fn takes_condition(signature: &str) -> bool {
    first_argument(signature).is_some_and(|argument| argument.contains(CONDITION))
}

/// 紧跟 receiver 的第一个参数；只有 receiver 时是 None。
pub(super) fn first_argument(signature: &str) -> Option<&str> {
    let header = signature.split('{').next().unwrap_or_default();
    let (_, parameters) = header.split_once('(')?;
    let (_, rest) = parameters.split_once(',')?;
    let argument = rest.split([',', ')']).next()?.trim();
    (!argument.is_empty()).then_some(argument)
}

fn signature(lines: &[&str], index: usize) -> String {
    lines[index..]
        .iter()
        .take(SIGNATURE_LINES)
        .copied()
        .collect::<Vec<_>>()
        .join(" ")
}
