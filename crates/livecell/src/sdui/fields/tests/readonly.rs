//! 选择类原生控件不认 HTML `readonly`：只读时仍可聚焦，带 `data-kxed-readonly`，ARIA 允许时再带 `aria-readonly`，不出 bind 与 restore；纯禁用不带只读标记，可编辑时照常绑定。

use crate::sdui::schema::ClosureCtx;
use crate::sdui::{
    AttrBagExt, Checkbox, CheckboxList, CheckboxOption, Chip, ChipGroup, ChipOption,
    ChoiceControlKind, Closure, ColorPicker, ElementKind, Field, FieldChrome, Radio, RadioOption,
    RenderOperation, RenderSink, SchemaComponent, SchemaComponentExt, SegmentedControl,
    SegmentedOption, Select, SelectOption, Slider, Toggle, ToggleButtonOption, ToggleButtons,
    Viewer, view,
};
use serde_json::json;
use std::collections::BTreeMap;

fn render(component: impl SchemaComponent) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let state = json!({});
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, true);
    component.render_schema_to_string(&ctx)
}

/// 带 `name="pick"` 的全部开始标签，即字段的原生控件。
fn controls(html: &str) -> Vec<&str> {
    let needle = "name=\"pick\"";
    let tags: Vec<&str> = html
        .match_indices(needle)
        .map(|(at, _)| {
            let start = html[..at].rfind('<').expect("tag start");
            &html[start..at + html[at..].find('>').expect("tag end")]
        })
        .collect();
    assert!(!tags.is_empty(), "{html}");
    tags
}

/// 每种选择类控件按同一个开关渲染一次，`$lock` 是字段通用层的 `readonly`、`disabled` 或 `readonly_if(false)`。
macro_rules! choices {
    ($lock:ident $(, $arg:expr)?) => {
        [
            render(Checkbox::make("pick").$lock($($arg)?)),
            render(Toggle::make("pick").$lock($($arg)?)),
            render(
                Radio::make("pick")
                    .options([RadioOption::new("a", "A"), RadioOption::new("b", "B")])
                    .$lock($($arg)?),
            ),
            render(CheckboxList::make("pick").options([CheckboxOption::new("a", "A")]).$lock($($arg)?)),
            render(ToggleButtons::make("pick").options([ToggleButtonOption::new("a", "A")]).$lock($($arg)?)),
            render(Select::make("pick").options([SelectOption::new("a", "A")]).$lock($($arg)?)),
            render(Slider::make("pick").$lock($($arg)?)),
            render(SegmentedControl::make("pick").options([SegmentedOption::new("a", "A")]).$lock($($arg)?)),
            render(Chip::make("pick").label("Pick").$lock($($arg)?)),
            render(ChipGroup::make("pick").options([ChipOption::new("a", "A")]).$lock($($arg)?)),
            render(ToggleButtons::make("pick").options([ToggleButtonOption::new("a", "A")]).multiple().$lock($($arg)?)),
            render(ChipGroup::make("pick").options([ChipOption::new("a", "A")]).multiple().$lock($($arg)?)),
        ]
    };
}

/// ARIA 不允许 radio 带 `aria-readonly`，其余选择类控件（checkbox、switch、select、slider）带。
fn announces(tag: &str) -> bool {
    !tag.contains("type=\"radio\"")
}

#[test]
fn readonly_choice_controls_stay_focusable_with_aria_readonly_and_no_binding() {
    for html in choices!(readonly) {
        for tag in controls(&html) {
            assert!(!tag.contains(" disabled"), "{tag}");
            assert!(tag.contains("data-kxed-readonly=\"true\""), "{tag}");
            assert_eq!(
                tag.contains("aria-readonly=\"true\""),
                announces(tag),
                "{tag}"
            );
            assert!(
                !tag.contains(" readonly"),
                "浏览器不认的 readonly 属性不再输出：{tag}"
            );
            assert!(!tag.contains("data-livecell-bind"), "{tag}");
            assert!(!tag.contains("data-livecell-restore"), "{tag}");
        }
    }
}

#[test]
fn disabled_choice_controls_carry_no_aria_readonly_and_editable_ones_stay_bound() {
    for html in choices!(disabled) {
        for tag in controls(&html) {
            assert!(tag.contains(" disabled"), "{tag}");
            assert!(!tag.contains("readonly"), "{tag}");
        }
    }
    for html in choices!(readonly_if, false) {
        for tag in controls(&html) {
            assert!(!tag.contains(" disabled"), "{tag}");
            assert!(!tag.contains("readonly"), "{tag}");
            assert!(tag.contains("data-livecell-bind"), "{tag}");
        }
    }
}

/// 只读的空勾选用户改不了，带原生 `required` 会让浏览器一直拦着表单提交。
#[test]
fn a_readonly_required_checkbox_is_announced_as_required_but_never_blocks_submit() {
    let tag = |field: Checkbox| controls(&render(field.required()))[0].to_owned();
    let readonly = tag(Checkbox::make("pick").readonly());
    assert!(readonly.contains("aria-required=\"true\""), "{readonly}");
    assert!(!readonly.contains(" required "), "{readonly}");
    let editable = tag(Checkbox::make("pick"));
    assert!(editable.contains(" required "), "{editable}");
}

#[test]
fn a_readonly_radio_group_announces_readonly_on_the_group() {
    let group = |html: &str| {
        let at = html.find("role=\"radiogroup\"").expect("radiogroup");
        let start = html[..at].rfind('<').unwrap();
        html[start..at + html[at..].find('>').unwrap()].to_string()
    };
    let radio = || Radio::make("pick").options([RadioOption::new("a", "A")]);
    let readonly = group(&render(radio().readonly()));
    assert!(readonly.contains("aria-readonly=\"true\""), "{readonly}");
    for html in [render(radio()), render(radio().disabled())] {
        assert!(!group(&html).contains("aria-readonly"), "{html}");
    }
}

/// 第三方写法的自定义 radio 卡片：只经公开的 `Field` 与 `PreparedField` 方法装配控件。
struct PlanCard {
    field: Field,
}

impl PlanCard {
    fn new(readonly: bool) -> Self {
        let mut field = Field::new("pick", ElementKind::new("acme-plan-card"));
        field.readonly = Closure::value(readonly);
        Self { field }
    }
}

impl SchemaComponent for PlanCard {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let prepared = self.field.prepare(ctx);
        let control = prepared
            .choice_control_attributes(ChoiceControlKind::Radio)
            .attr("type", "radio")
            .name(&prepared.name)
            .attr("value", "a");
        prepared.wrap(view! { <input ..control> }, FieldChrome::Group, None, sink);
    }
}

/// 权限矩阵这类每行一个 checkbox 的自定义字段：每个子控件绑自己的 store key。
struct PermissionMatrix {
    field: Field,
}

impl PermissionMatrix {
    fn new(readonly: bool) -> Self {
        let mut field = Field::new("pick", ElementKind::new("acme-permissions"));
        field.readonly = Closure::value(readonly);
        Self { field }
    }
}

impl SchemaComponent for PermissionMatrix {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let prepared = self.field.prepare(ctx);
        let rows: Vec<_> = (0..2)
            .map(|row| {
                let target = format!("field:{}.{row}", prepared.name);
                prepared
                    .choice_control_attributes_for(target, ChoiceControlKind::Checkbox)
                    .attr("type", "checkbox")
                    .name(&prepared.name)
            })
            .collect();
        prepared.wrap(
            view! {
                @for (idx, row) in rows.iter().enumerate() key=idx {
                    <input ..row>
                }
            },
            FieldChrome::Group,
            None,
            sink,
        );
    }
}

#[test]
fn per_key_choice_controls_lock_when_readonly_and_bind_their_own_key_when_editable() {
    let locked = render(PermissionMatrix::new(true));
    let locked = controls(&locked);
    assert_eq!(locked.len(), 2, "{locked:?}");
    for tag in locked {
        assert!(!tag.contains(" disabled"), "{tag}");
        assert!(tag.contains("data-kxed-readonly=\"true\""), "{tag}");
        assert!(tag.contains("aria-readonly=\"true\""), "{tag}");
        assert!(!tag.contains(" readonly"), "{tag}");
        assert!(!tag.contains("data-livecell-bind"), "{tag}");
    }
    let editable = render(PermissionMatrix::new(false));
    let editable = controls(&editable);
    for (row, tag) in editable.iter().enumerate() {
        assert!(!tag.contains(" disabled"), "{tag}");
        let bind = format!("data-livecell-bind=\"field:pick.{row}\"");
        assert!(tag.contains(&bind), "{tag}");
    }
}

#[test]
fn a_custom_choice_field_gets_the_builtin_readonly_attributes() {
    for tag in controls(&render(PlanCard::new(true))) {
        assert!(!tag.contains(" disabled"), "{tag}");
        assert!(tag.contains("data-kxed-readonly=\"true\""), "{tag}");
        assert!(!tag.contains(" readonly"), "{tag}");
        assert!(!tag.contains("aria-readonly"), "{tag}");
        assert!(!tag.contains("data-livecell-bind"), "{tag}");
    }
    for tag in controls(&render(PlanCard::new(false))) {
        assert!(!tag.contains(" disabled"), "{tag}");
        assert!(tag.contains("data-livecell-bind"), "{tag}");
    }
}

#[test]
fn a_locked_searchable_select_disables_every_option_button() {
    let select = || {
        Select::make("pick")
            .options([SelectOption::new("a", "A"), SelectOption::new("b", "B")])
            .searchable()
    };
    let options = |html: &str| {
        html.match_indices("role=\"option\"")
            .map(|(at, _)| {
                let start = html[..at].rfind('<').expect("tag start");
                html[start..at + html[at..].find('>').expect("tag end")].to_string()
            })
            .collect::<Vec<_>>()
    };
    for html in [render(select().readonly()), render(select().disabled())] {
        let buttons = options(&html);
        assert_eq!(buttons.len(), 2, "{html}");
        assert!(
            buttons.iter().all(|button| button.contains(" disabled")),
            "{html}"
        );
    }
    let editable = options(&render(select()));
    assert!(
        editable.iter().all(|button| !button.contains(" disabled")),
        "{editable:?}"
    );
}

#[test]
fn a_readonly_custom_select_stays_focusable_but_cannot_open() {
    for multiple in [false, true] {
        let select = Select::make("pick").options([SelectOption::new("a", "A")]);
        let select = if multiple { select.multiple() } else { select };
        let html = render(select.readonly());
        let at = html.find("role=\"combobox\"").expect("trigger");
        let start = html[..at].rfind('<').unwrap();
        let tag = &html[start..at + html[at..].find('>').unwrap()];
        assert!(tag.contains("aria-readonly=\"true\""), "{tag}");
        assert!(tag.contains("tabindex=\"0\""), "{tag}");
        assert!(!tag.contains("x-on:click"), "{tag}");
        assert!(!tag.contains("x-on:keydown"), "{tag}");
        assert!(!html.contains("kxed-select-clear"), "{html}");
    }
}

#[test]
fn a_locked_color_picker_locks_its_text_input_and_disables_palette_controls() {
    let trigger_tag = |html: &str| {
        let at = html
            .find("class=\"kxed-color-swatch-trigger\"")
            .expect("trigger");
        let start = html[..at].rfind('<').unwrap();
        let end = at + html[at..].find('>').unwrap();
        html[start..end].to_string()
    };
    let readonly = render(ColorPicker::make("pick").readonly());
    assert!(controls(&readonly)[0].contains(" readonly"), "{readonly}");
    assert!(trigger_tag(&readonly).contains(" disabled"), "{readonly}");
    assert!(!readonly.contains("x-on:focus=\"show()\""), "{readonly}");

    let disabled = render(ColorPicker::make("pick").disabled());
    assert!(controls(&disabled)[0].contains(" disabled"), "{disabled}");
    assert!(trigger_tag(&disabled).contains(" disabled"), "{disabled}");
    assert!(!disabled.contains("x-on:focus=\"show()\""), "{disabled}");
}
