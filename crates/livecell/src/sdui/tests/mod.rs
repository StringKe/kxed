mod i18n;
mod procedures;
mod remote_fields;
mod surface;
mod tooltips;
mod ux_dx_polish;

use crate::sdui::*;
use std::collections::BTreeMap;

#[test]
fn common_components_emit_semantic_classes_and_livecell_directives() {
    let textarea = Textarea::make("bio").rows(6).live().render().into_string();
    let select = Select::make("status")
        .options([SelectOption::new("active", "Active")])
        .value("active")
        .live()
        .render()
        .into_string();
    let checkbox = Checkbox::make("enabled")
        .checked(true)
        .live()
        .render()
        .into_string();
    let button = Button::make("Save")
        .action("save")
        .color(Color::Danger)
        .outlined()
        .render()
        .into_string();
    let link = Link::make("Next", "/next").render().into_string();
    let radio = Radio::make("role")
        .options([RadioOption::new("admin", "Admin")])
        .live()
        .render()
        .into_string();
    let toggle = Toggle::make("alerts").live().render().into_string();
    let list = CheckboxList::make("roles")
        .options([CheckboxOption::new("ops", "Ops")])
        .render()
        .into_string();
    let section = Section::make("Profile")
        .description("Account")
        .schema(Schema::new().component(Hidden::make("id").value("1")))
        .render()
        .into_string();
    assert!(
        textarea.contains("kxed-textarea")
            && textarea.contains("field:bio")
            && textarea.contains("kxed-input-wrap")
    );
    assert!(
        !select.contains("<select")
            && select.contains("kxed-select")
            && select.contains("role=\"combobox\"")
            && select.contains("aria-selected=\"true\"")
    );
    assert!(checkbox.contains("type=\"checkbox\"") && checkbox.contains(" checked"));
    assert!(
        button.contains("data-livecell-click=\"save\"")
            && button.contains("kxed-color-danger")
            && button.contains("kxed-button-outlined")
    );
    let action = Button::make("Load")
        .action("load")
        .arguments([
            serde_json::json!(142),
            serde_json::json!({"view": "active"}),
        ])
        .metadata(serde_json::json!({"source": "toolbar"}))
        .render()
        .into_string();
    assert!(action.contains("data-livecell-params=\"[142,{&quot;view&quot;:&quot;active&quot;}]\""));
    assert!(action.contains("data-livecell-metadata=\"{&quot;source&quot;:&quot;toolbar&quot;}\""));
    assert!(link.contains("data-livecell-navigate"));
    assert!(radio.contains("kxed-radio-group") && radio.contains("field:role"));
    assert!(toggle.contains("kxed-toggle") && toggle.contains("role=\"switch\""));
    assert!(list.contains("kxed-checkbox-list"));
    assert!(section.contains("kxed-section") && section.contains("type=\"hidden\""));
    let number = NumberInput::make("amount")
        .value("12.5")
        .min("0")
        .max("100")
        .step("0.5")
        .live()
        .render()
        .into_string();
    assert!(
        number.contains("type=\"text\"")
            && number.contains("step=\"0.5\"")
            && number.contains("data-livecell-number-input")
    );

    let multiple = Select::make("countries")
        .options([
            SelectOption::new("ae", "United Arab Emirates"),
            SelectOption::new("us", "United States"),
            SelectOption::new("gb", "United Kingdom"),
        ])
        .values(["ae", "gb"])
        .multiple()
        .live()
        .render()
        .into_string();
    assert!(!multiple.contains("<select"), "{multiple}");
    assert!(
        multiple.contains("aria-multiselectable=\"true\""),
        "{multiple}"
    );
    assert!(
        multiple.contains("data-livecell-value=\"array\""),
        "{multiple}"
    );
    assert_eq!(
        multiple.matches("aria-selected=\"true\"").count(),
        2,
        "{multiple}"
    );
    assert!(list.contains("data-livecell-value=\"array\""));

    let focused = TextInput::make("search")
        .live_with(
            LiveBinding::new()
                .on_focus()
                .on_blur()
                .debounce(std::time::Duration::from_millis(200)),
        )
        .render()
        .into_string();
    assert!(focused.contains("data-livecell-events=\"blur,focus\""));
    assert!(focused.contains("data-livecell-debounce=\"200\""));
    let changed = Select::make("country")
        .live_with(LiveBinding::new().on_change())
        .render()
        .into_string();
    assert!(changed.contains("data-livecell-events=\"change\""));
}

/// 不在其他测试里出现的交互组件，渲染输出的 Alpine 表达式都要落在 CSP 子集里。
#[test]
fn interactive_components_stay_inside_the_alpine_csp_subset() {
    let options = [SelectOption::new("ae", "United Arab Emirates")];
    let rendered = [
        Spoiler::make("terms").render(),
        ThemeSwitch::make().render(),
        Alert::info("Heads up").closable().render(),
        Section::make("Profile").collapsible().collapsed().render(),
        CheckboxList::make("roles")
            .options([CheckboxOption::new("ops", "Ops")])
            .searchable()
            .render(),
        Select::make("country")
            .options(options.clone())
            .searchable()
            .render(),
        Select::make("plain_country")
            .options(options.clone())
            .render(),
        Select::make("multi_country")
            .options(options)
            .multiple()
            .render(),
        TextInput::make("secret").password().revealable().render(),
        Image::make("https://example.com/a.png", "A").render(),
        Avatar::make("Ada")
            .src("https://example.com/ada.png")
            .render(),
        Code::block("fn main() {}").copyable().render(),
        Tooltip::make("Help", Button::make("?")).render(),
    ];
    for html in rendered {
        let html = html.into_string();
        assert!(
            html.contains("x-") || html.contains("data-livecell") || html.contains("data-kxed-"),
            "{html}"
        );
        crate::sdui::csp_subset::assert_csp_subset(&html);
    }
}

#[test]
fn closures_see_name_then_state() {
    let html = TextInput::make(|ctx: &ClosureCtx| {
        assert!(ctx.name().is_empty());
        "email".to_string()
    })
    .value(|ctx: &ClosureCtx| {
        assert_eq!(ctx.name(), "email");
        assert!(ctx.state().is_none());
        "a@b.c".to_string()
    })
    .label(|ctx: &ClosureCtx| format!("{}:{}", ctx.name(), ctx.state().unwrap()))
    .required_if(|ctx: &ClosureCtx| ctx.state() == Some("a@b.c"))
    .render()
    .into_string();
    assert!(html.contains("name=\"email\""));
    assert!(html.contains("value=\"a@b.c\""));
    assert!(html.contains("email:a@b.c"));
    assert!(html.contains("aria-required=\"true\""));
    let button = Button::make(|_: &ClosureCtx| "Save".to_string())
        .action(|_: &ClosureCtx| "save".to_string())
        .color(|_: &ClosureCtx| Color::Danger)
        .render()
        .into_string();
    assert!(
        button.contains("data-livecell-click=\"save\"") && button.contains("kxed-color-danger")
    );
}

#[test]
fn heterogeneous_schema_propagates_context_through_nested_layouts() {
    let section = Section::make(|ctx: &ClosureCtx| format!("{} section", ctx.name())).schema((
        Grid::make(|ctx: &ClosureCtx| if ctx.state() == Some("ready") { 2 } else { 1 }).schema((
            TextInput::make(|ctx: &ClosureCtx| format!("{}-name", ctx.name()))
                .value(|ctx: &ClosureCtx| format!("value-for-{}", ctx.name()))
                .label(|ctx: &ClosureCtx| format!("{}:{}", ctx.name(), ctx.state().unwrap())),
            Button::make(|ctx: &ClosureCtx| format!("Save {}", ctx.name())).action("save"),
        )),
        Link::make(
            |ctx: &ClosureCtx| format!("Open {}", ctx.name()),
            "/profile",
        ),
    ));

    let html = section
        .render_schema(&ClosureCtx::new("profile", Some("ready")))
        .into_string();
    assert!(html.contains("profile section"));
    assert!(html.contains("--kxed-cols:2"));
    assert!(html.contains("name=\"profile-name\""));
    assert!(html.contains("profile-name:value-for-profile-name"));
    assert!(html.contains("Save profile"));
    assert!(html.contains("Open profile"));

    let homogeneous = Fieldset::make("Metadata")
        .schema([Hidden::make("first"), Hidden::make("second")])
        .render();
    assert!(homogeneous.__rendered().contains("name=\"first\""));
    assert!(homogeneous.__rendered().contains("name=\"second\""));
}

#[test]
fn external_link_navigation_and_browser_attributes_are_independent() {
    let external = Link::make("Docs", "https://example.test")
        .external()
        .render()
        .into_string();
    assert!(!external.contains("data-livecell-navigate"));
    assert!(!external.contains("target="));
    assert!(!external.contains("rel="));

    let new_tab = Link::make("Docs", "https://example.test")
        .external()
        .target("_blank")
        .rel("noopener noreferrer")
        .render()
        .into_string();
    assert!(new_tab.contains("target=\"_blank\""));
    assert!(new_tab.contains("rel=\"noopener noreferrer\""));
}

#[test]
fn specialized_fields_only_apply_supported_chrome() {
    assert!(Hidden::make("token")
        .visible(false)
        .render()
        .__rendered()
        .is_empty());

    let placeholder = Placeholder::make("summary")
        .label("Summary")
        .content_html(Html::dangerously_from_raw("<strong>Ready</strong>"))
        .class("summary-content")
        .extra_content_attribute("data-summary", "ready")
        .alpine("x-show", "open")
        .render()
        .into_string();
    assert!(placeholder.contains("kxed-placeholder summary-content"));
    assert!(placeholder.contains("data-summary=\"ready\""));
    assert!(placeholder.contains("x-show=\"open\""));
    assert!(placeholder.contains("<strong>Ready</strong>"));
}

#[test]
fn render_context_applies_validation_and_explicit_error_wins() {
    let errors = BTreeMap::from([("name".to_string(), vec!["Automatic error".to_string()])]);
    let ctx = RenderCtx::with_validation("page", 1, &errors);
    let automatic = ctx
        .render(TextInput::make("name").label("Name"))
        .into_string();
    assert!(automatic.contains("aria-invalid=\"true\""));
    assert!(automatic.contains("aria-describedby=\"name-error\""));
    assert!(automatic.contains("id=\"name-error\""));
    assert!(automatic.contains("data-livecell-error-for=\"name\""));
    assert!(automatic.contains("Automatic error"));

    let explicit = ctx
        .render(TextInput::make("name").error("Explicit error"))
        .into_string();
    assert!(explicit.contains("Explicit error"));
    assert!(!explicit.contains("Automatic error"));
}

#[test]
fn render_context_propagates_cross_field_state_and_identity() {
    let state = serde_json::json!({"status": "active", "profile": {"country": "ae"}});
    let viewer = Viewer::authenticated("alice");
    let base = RenderCtx::new("page", 2);
    let ctx = base.with_schema(&state, &viewer, RenderOperation::Event);
    let html = ctx
        .render(
            TextInput::make("company")
                .visible(|ctx: &ClosureCtx| {
                    ctx.get("status").and_then(serde_json::Value::as_str) == Some("active")
                })
                .label(|ctx: &ClosureCtx| {
                    format!(
                        "{}:{}",
                        ctx.viewer().and_then(Viewer::subject).unwrap_or_default(),
                        ctx.get("profile.country")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default()
                    )
                }),
        )
        .into_string();

    assert!(html.contains("alice:ae"));
}

#[test]
fn component_assets_follow_html_composition_and_deduplicate() {
    let style = crate::sdui::style!(remote: "https://example.test/profile.css");
    let script = crate::sdui::script!(remote: "https://example.test/profile.js");
    let html = Section::make("Profile")
        .style(style)
        .schema((
            TextInput::make("name")
                .class("profile-name")
                .style(style)
                .script(script),
            Button::make("Save").action("save").script(script),
        ))
        .render();
    let descriptors = html.assets().descriptors();

    assert_eq!(descriptors.len(), 2);
    assert!(matches!(descriptors[0], AssetDescriptor::Style { .. }));
    assert!(matches!(descriptors[1], AssetDescriptor::Script { .. }));
}
