//! 选项类字段共用件。Select、Radio、CheckboxList 与 ToggleButtons 的差异只在控件本身，选项文案、描述与多列栅格四个字段完全一致，集中在这里避免各写一份。

#[cfg(test)]
mod tests;

use crate::sdui::fields::pin_input::carrier::without_attrs;
use crate::sdui::layouts::GridColumns;
use crate::sdui::schema::{ChoiceControlKind, ClosureCtx, ElementKind, prepared::PreparedField};
use crate::sdui::{AttrBag, AttrBagExt, PreEscaped, RenderSsr, RenderSsrExt, Style, view};

/// 单选或多选组里一个原生输入的属性。必填属于整组，逐项写会让读屏把每一项都念成必填：多选去掉逐项必填（原生表单还会要求全部勾上）；`radio` 角色不认 `aria-required`，只留本来就按组生效的原生 `required`。
pub(super) fn option_input_attributes(prepared: &PreparedField<'_>, multiple: bool) -> AttrBag {
    let (kind, dropped): (_, &[&str]) = if multiple {
        (ChoiceControlKind::Checkbox, &["required", "aria-required"])
    } else {
        (ChoiceControlKind::Radio, &["aria-required"])
    };
    without_attrs(&prepared.choice_control_attributes(kind), dropped)
}

/// 选项组容器的角色与必填：单选是认 `aria-required` 的 `radiogroup`，多选是 `group`，必填走 [`required_note`]。
pub(super) fn required_group(
    prepared: &PreparedField<'_>,
    group: AttrBag,
    multiple: bool,
) -> (AttrBag, String) {
    if multiple {
        return required_note(prepared, group.role("group"));
    }
    let mut group = group.role("radiogroup");
    let ctx = prepared.ctx();
    if prepared.field().is_required(&ctx) {
        group = group.aria("required", "true");
    }
    // `radio` 角色不认 `aria-readonly`，单选的只读写在组上。
    if prepared.field().is_readonly(&ctx) && !prepared.field().is_disabled(&ctx) {
        group = group.aria("readonly", "true");
    }
    (group, String::new())
}

/// `group` 与 `button` 角色不认 `aria-required`，必填改用一段仅读屏可见的说明交代。返回的说明 HTML 要放在控件外：组内的 `:first-child` 与网格位留给选项，按钮里的文字会混进可访问名。
pub(super) fn required_note(prepared: &PreparedField<'_>, control: AttrBag) -> (AttrBag, String) {
    let ctx = prepared.ctx();
    if !prepared.field().is_required(&ctx) {
        return (control, String::new());
    }
    let control = without_attrs(&control, &["aria-required"]);
    let id = format!("{}-required", prepared.name);
    let described = control
        .entries()
        .iter()
        .find(|(name, _)| *name == "aria-describedby")
        .and_then(|(_, value)| value.as_ref());
    let described = match described {
        Some(ids) => format!("{ids} {id}"),
        None => id.clone(),
    };
    let hint = ctx.sdui("sdui-required-hint");
    let note = view! { <span id={&id} class="kxed-sr-only">{hint.as_str()}</span> };
    let note = note.render_to_string();
    (control.aria("describedby", described), note)
}

/// 选项在多列栅格里的填充顺序。`Row` 逐行铺开，`Column` 先填满一列再换列。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GridDirection {
    #[default]
    Row,
    Column,
}

/// 选项类字段共用的样式表，随字段 HTML 一起收集，页面不必手动引入。
pub(super) fn choice_style() -> Style {
    crate::sdui::style!(file: "assets/choice.css")
}

/// 多列排布配置。列数缺省时不写任何样式，选项仍按各自控件的默认排版走，因此单列渲染的输出与未配置列数时一致。
#[derive(Clone, Default)]
pub(super) struct OptionGrid {
    pub columns: GridColumns,
    direction: GridDirection,
}

impl OptionGrid {
    pub fn set_direction(&mut self, direction: GridDirection) {
        self.direction = direction;
    }

    /// 每一档求值成 `--kxed-cols*` 与 `--kxed-rows*`。列填充需要显式行数，行数按选项条数在服务端算好，浏览器不必再数一遍。
    /// `leading_rows` 是排在选项前面、独占整行的元素条数，例如搜索框。
    fn declarations(
        &self,
        ctx: &ClosureCtx<'_>,
        options: usize,
        leading_rows: usize,
    ) -> Option<String> {
        let GridColumns {
            base,
            small,
            medium,
            large,
        } = &self.columns;
        if base.is_none() && small.is_none() && medium.is_none() && large.is_none() {
            return None;
        }
        let declare = |tier: &str, columns: u8| {
            let columns = columns.max(1);
            let rows = options.div_ceil(usize::from(columns)).max(1) + leading_rows;
            format!("--kxed-cols{tier}:{columns};--kxed-rows{tier}:{rows}")
        };
        // 基础档缺省也要写行数：按列填充时没有行数会排成一横行。
        let mut declarations = vec![declare("", base.as_ref().map_or(1, |c| c.get(ctx)))];
        for (tier, columns) in [("-sm", small), ("-md", medium), ("-lg", large)] {
            if let Some(columns) = columns {
                declarations.push(declare(tier, columns.get(ctx)));
            }
        }
        Some(declarations.join(";"))
    }
}

macro_rules! option_columns_builders {
    () => {
        /// 选项分成几列排布，与 `Grid` 同一套档位：这是基础档，更宽的取值链 `columns_sm`、`columns_md` 与 `columns_lg`。容器窄于 36rem 时一律单列。四档都缺省时不带任何栅格属性。
        pub fn columns(mut self, columns: impl $crate::sdui::IntoClosure<u8>) -> Self {
            self.grid.columns.base = Some(columns.into_closure());
            self
        }

        pub fn columns_sm(mut self, columns: impl $crate::sdui::IntoClosure<u8>) -> Self {
            self.grid.columns.small = Some(columns.into_closure());
            self
        }

        pub fn columns_md(mut self, columns: impl $crate::sdui::IntoClosure<u8>) -> Self {
            self.grid.columns.medium = Some(columns.into_closure());
            self
        }

        pub fn columns_lg(mut self, columns: impl $crate::sdui::IntoClosure<u8>) -> Self {
            self.grid.columns.large = Some(columns.into_closure());
            self
        }
    };
}
pub(super) use option_columns_builders;

/// 把多列样式写到选项容器上。列数未配置时原样返回，容器不带任何多余属性。
pub(super) fn apply_grid(
    group: AttrBag,
    grid: &OptionGrid,
    ctx: &ClosureCtx<'_>,
    options: usize,
    leading_rows: usize,
) -> AttrBag {
    let Some(declarations) = grid.declarations(ctx, options, leading_rows) else {
        return group;
    };
    let group = group
        .class(ElementKind::OPTIONS_GRID.default_classes())
        .attr("style", declarations);
    match grid.direction {
        GridDirection::Row => group,
        GridDirection::Column => group.data("kxed-flow", "column"),
    }
}

/// 一条选项的可见文案。`html` 是显式出口，默认关，打开时经 `sanitize_html` 清洗后不转义；作者不主动打开时标签与描述一律转义输出。
#[derive(Clone, Copy)]
pub(super) struct OptionText<'a> {
    label: &'a str,
    description: Option<&'a str>,
    html: bool,
    wrap: bool,
}

impl<'a> OptionText<'a> {
    /// 只有标签的常见形态：直接输出标签内容，不套额外元素。
    pub fn plain(label: &'a str) -> Self {
        Self {
            label,
            description: None,
            html: false,
            wrap: true,
        }
    }

    pub fn describe(mut self, description: Option<&'a str>) -> Self {
        self.description = description.filter(|text| !text.is_empty());
        self
    }

    pub fn with_html(mut self, html: bool) -> Self {
        self.html = html;
        self
    }

    pub fn with_wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self
    }

    /// 描述会把选项撑成两行，控件因此要对齐第一行而不是整块的垂直中线。
    pub fn is_stacked(&self) -> bool {
        self.description.is_some()
    }

    pub fn view(self) -> impl RenderSsr + 'a {
        let plain = self.description.is_none() && self.wrap;
        let label = plain.then(|| self.markup(self.label));
        let wrapped = (!plain).then(|| {
            let mut attrs = AttrBag::new().class(ElementKind::OPTION_TEXT.default_classes());
            if !self.wrap {
                attrs = attrs.class(ElementKind::OPTION_NOWRAP.default_classes());
            }
            let label_class = ElementKind::OPTION_LABEL.default_classes();
            let desc_class = ElementKind::OPTION_DESCRIPTION.default_classes();
            view! {
                <span ..attrs>
                    <span class=label_class>{self.markup(self.label)}</span>
                    @match self.description {
                        Some(description) => {
                            <span class=desc_class>{self.markup(description)}</span>
                        },
                        None => {},
                    }
                </span>
            }
        });
        (label, wrapped)
    }

    fn markup(self, text: &'a str) -> impl RenderSsr + 'a {
        (
            self.html
                .then(|| PreEscaped(crate::sdui::sanitize_html(text))),
            (!self.html).then_some(text),
        )
    }
}

/// 布尔选项的固定取值。Radio 与 ToggleButtons 都用它，`Field::bind_bool` 把 "1"/"0" 与 true/false 归一到同一组真值，两边因此互通。
pub(super) const TRUE_VALUE: &str = "1";
pub(super) const FALSE_VALUE: &str = "0";

/// 把 store 里的布尔量归一成 "1"/"0"。文本字段路径读到的是 `true`/`false` 字面量，不归一就会与选项值比不上，布尔单选因此选不中。
pub(super) fn boolean_value(state: &str) -> String {
    match crate::sdui::value::text_state(state) {
        Some(true) => TRUE_VALUE.to_string(),
        Some(false) => FALSE_VALUE.to_string(),
        None => state.to_string(),
    }
}

/// 生成 `CheckboxOption` / `RadioOption` 共享的选项结构与构建器，保留各自独立公开类型。
macro_rules! define_choice_option {
    ($name:ident) => {
        #[derive(Clone)]
        pub struct $name {
            pub(super) value: Closure<String>,
            pub(super) label: Closure<String>,
            description: Option<Closure<String>>,
            pub(super) disabled: Closure<bool>,
        }

        impl $name {
            pub fn new(value: impl IntoClosure<String>, label: impl IntoClosure<String>) -> Self {
                Self {
                    value: value.into_closure(),
                    label: label.into_closure(),
                    description: None,
                    disabled: Closure::value(false),
                }
            }

            /// 选项的副标题，排在标签下面，与标签同属一个 `<label>` 因此点击区域不变。
            pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
                self.description = Some(description.into_closure());
                self
            }

            pub fn disabled(self) -> Self {
                self.disabled_if(true)
            }

            pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
                self.disabled = disabled.into_closure();
                self
            }

            pub(super) fn description_text(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
                self.description
                    .as_ref()
                    .map(|description| description.get(ctx))
                    .filter(|text| !text.is_empty())
            }
        }
    };
}
pub(super) use define_choice_option;
