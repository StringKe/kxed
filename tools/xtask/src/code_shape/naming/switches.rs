//! SDUI、Fly 与 engine 的开关只有 `x()` 加 `x_if(..)` 与 `without_x()` 加 `without_x_if(..)` 两种形状：开关不收裸 `bool`，
//! 无参开关不以 `show_`、`hide_` 开头，`-able` 能力词不加 `with_`，有收闭包的 `visible` 的 impl 同时有 `hidden_if`。规则见 `docs/NAMING.md` 第 3 节。

use super::exceptions::BOOL_CONDITIONS;
use super::setters::{first_argument, takes_condition};

const COMPONENT_ROOTS: &[&str] = &[
    "plugins/livecell/sdui/",
    "plugins/livecell/fly/",
    "plugins/livecell/engine/",
];
/// 类型化 HTML builder 照抄 HTML 布尔属性名（`hidden(bool)`、`autofocus(bool)`），不是组件开关。
const HTML_BUILDERS: &str = "plugins/livecell/engine/src/elements/";
/// 值类型替换一个数据字段的 setter 照收 `bool`，例如 `RecordPage::with_more(bool)`。
const VALUE_PREFIX: &str = "with_";
/// 显示一个默认隐藏的部件写 `with_x()`，关掉一项默认行为写 `without_x()`。
const DISPLAY_PREFIXES: &[&str] = &["show_", "hide_"];
/// 照抄 Filament 的能力形容词保留裸名（`copyable()`），只有名词部件写 `with_x()`。
const CAPABILITY_SUFFIX: &str = "able";
const VISIBLE: &str = "visible";
const HIDDEN_IF: &str = "hidden_if";

/// 一个文件里按 impl 分段收集的开关，由 `setters::failures` 逐个 setter 交进来。
pub(super) struct Switches<'a> {
    name: &'a str,
    enabled: bool,
    visible: Option<(usize, String)>,
    hidden: bool,
    failures: Vec<String>,
}

impl<'a> Switches<'a> {
    pub(super) fn new(name: &'a str) -> Self {
        Self {
            name,
            enabled: COMPONENT_ROOTS.iter().any(|root| name.starts_with(root))
                && !name.starts_with(HTML_BUILDERS),
            visible: None,
            hidden: false,
            failures: Vec::new(),
        }
    }

    /// 新的 impl 开始，结算上一段的 `visible` 与 `hidden_if`。
    pub(super) fn begin_impl(&mut self) {
        self.settle();
    }

    pub(super) fn setter(
        &mut self,
        line: usize,
        owner: Option<&str>,
        setter: &str,
        signature: &str,
    ) {
        if !self.enabled {
            return;
        }
        let name = self.name;
        let path = owner.map_or_else(|| setter.to_owned(), |owner| format!("{owner}::{setter}"));
        let argument = first_argument(signature);
        let bare_bool = argument
            .and_then(|argument| argument.split_once(':'))
            .is_some_and(|(_, kind)| kind.trim() == "bool");
        if bare_bool
            && !setter.starts_with(VALUE_PREFIX)
            && !BOOL_CONDITIONS.contains(&path.as_str())
        {
            self.failures.push(format!("{name}:{line}: `{path}` takes a bare bool; write the switch as `x()` plus `x_if(..)`, or `without_x()` plus `without_x_if(..)` when it turns off a default, with the `_if` variant taking `IntoClosure<bool>`; a value type replacing a data field writes `with_<field>(bool)`, a pure data node registers in exceptions::BOOL_CONDITIONS"));
        }
        if argument.is_none()
            && DISPLAY_PREFIXES
                .iter()
                .any(|prefix| setter.starts_with(prefix))
        {
            self.failures.push(format!("{name}:{line}: `{path}` is a switch without arguments; write `with_x()` to show a part hidden by default and `without_x()` to turn off a default, not `show_` or `hide_`"));
        }
        if argument.is_none()
            && setter
                .strip_prefix(VALUE_PREFIX)
                .is_some_and(|rest| rest.ends_with(CAPABILITY_SUFFIX))
        {
            self.failures.push(format!("{name}:{line}: `{path}` turns on a capability; keep the Filament adjective bare (`copyable()`, `clearable()`), `with_x()` is only for a noun part such as `with_edges()`"));
        }
        if setter == VISIBLE && takes_condition(signature) {
            self.visible = Some((line, path));
        }
        self.hidden |= setter == HIDDEN_IF;
    }

    pub(super) fn finish(mut self) -> Vec<String> {
        self.settle();
        self.failures
    }

    fn settle(&mut self) {
        if let Some((line, path)) = self.visible.take().filter(|_| !self.hidden) {
            let name = self.name;
            self.failures.push(format!("{name}:{line}: `{path}` takes an `IntoClosure<bool>` condition but its impl has no `hidden_if`; add `hidden()` plus `hidden_if(..)` that negate the same field, as on Action and form fields"));
        }
        self.hidden = false;
    }
}
