use super::setters::failures;

const SDUI: &str = "plugins/livecell/sdui/src/lib.rs";

#[test]
fn component_switches_in_the_two_shapes_pass() {
    let source = [
        "impl Chart {",
        "    pub fn without_legend(mut self) -> Self {",
        "    pub fn with_edges(mut self) -> Self {",
        "    pub fn with_lines_if(mut self, show: impl IntoClosure<bool>) -> Self {",
        "    pub fn show_label(mut self, label: impl IntoClosure<String>) -> Self {",
        "    pub fn visible(mut self, visible: impl IntoClosure<bool>) -> Self {",
        "    pub fn hidden_if(mut self, hidden: impl IntoClosure<bool>) -> Self {",
        "}",
        "impl RecordPage {",
        "    pub fn with_more(mut self, has_more: bool) -> Self {",
        "}",
        "impl TreeNode {",
        "    pub fn disabled_if(mut self, disabled: bool) -> Self {",
        "}",
        "macro_rules! field_visibility_builders {",
        "        pub fn visible(mut self, visible: impl $crate::IntoClosure<bool>) -> Self {",
        "        pub fn hidden_if(mut self, hidden: impl $crate::IntoClosure<bool>) -> Self {",
        "}",
    ];
    assert_eq!(failures(SDUI, &source), Vec::<String>::new());
}

#[test]
fn bare_bool_switches_display_prefixes_and_unpaired_visible_fail() {
    let source = [
        "impl Chart {",
        "    pub fn legend(mut self, legend: bool) -> Self {",
        "    pub fn hide_info(mut self) -> Self {",
        "    pub fn show_total(",
        "        mut self,",
        "    ) -> Self {",
        "}",
        "impl TenantOption {",
        "    pub fn current_if(mut self, current: bool) -> Self {",
        "    pub fn visible(mut self, visible: impl IntoClosure<bool>) -> Self {",
        "}",
        "impl Timeline {",
        "    pub fn visible(mut self, visible: impl IntoClosure<bool>) -> Self {",
    ];
    let bare = |line: usize, path: &str| {
        format!("{SDUI}:{line}: `{path}` takes a bare bool; write the switch as `x()` plus `x_if(..)`, or `without_x()` plus `without_x_if(..)` when it turns off a default, with the `_if` variant taking `IntoClosure<bool>`; a value type replacing a data field writes `with_<field>(bool)`, a pure data node registers in exceptions::BOOL_CONDITIONS")
    };
    let display = |line: usize, path: &str| {
        format!("{SDUI}:{line}: `{path}` is a switch without arguments; write `with_x()` to show a part hidden by default and `without_x()` to turn off a default, not `show_` or `hide_`")
    };
    let unpaired = |line: usize, path: &str| {
        format!("{SDUI}:{line}: `{path}` takes an `IntoClosure<bool>` condition but its impl has no `hidden_if`; add `hidden()` plus `hidden_if(..)` that negate the same field, as on Action and form fields")
    };
    assert_eq!(
        failures(SDUI, &source),
        [
            bare(2, "Chart::legend"),
            display(3, "Chart::hide_info"),
            display(4, "Chart::show_total"),
            bare(9, "TenantOption::current_if"),
            unpaired(10, "TenantOption::visible"),
            unpaired(13, "Timeline::visible"),
        ]
    );
}

#[test]
fn switch_shapes_outside_sdui_and_fly_are_not_checked() {
    let source = [
        "impl Attributes {",
        "    pub fn hidden(mut self, value: bool) -> Self {",
        "    pub fn show_total(mut self) -> Self {",
        "    pub fn visible(mut self, visible: impl IntoClosure<bool>) -> Self {",
        "}",
    ];
    assert_eq!(
        failures("plugins/livecell/engine/src/lib.rs", &source),
        Vec::<String>::new()
    );
}
