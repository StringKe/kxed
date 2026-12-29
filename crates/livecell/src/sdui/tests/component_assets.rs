use crate::sdui::bundles::{
    FORM_WIDGETS_SCRIPT as FORM, RICHTEXT_SCRIPT as RICHTEXT, SDUI_COMPONENTS_SCRIPT as COMPONENTS,
    TABLE_GRID_SCRIPT as GRID, UI_EXTRAS_SCRIPT as UI, UPLOAD_SCRIPT as UPLOAD,
};
use crate::sdui::*;
use proptest::prelude::*;
use serde_json::json;

fn assert_scripts(assets: &kxed_view::Assets, expected: &[Script]) {
    for script in [COMPONENTS, FORM, UI, UPLOAD, GRID, RICHTEXT] {
        let (_, reference) = render_with_assets(|sink| push_script(sink, script));
        let required = &reference.items()[0];
        let count = assets
            .items()
            .iter()
            .filter(|item| *item == required)
            .count();
        assert_eq!(
            count,
            usize::from(expected.contains(&script)),
            "{}",
            required.dedup_key()
        );
    }
}

fn check(component: impl SchemaComponent, marker: &str, expected: &[Script]) {
    let (html, assets) = component.render_schema_with_assets(&ClosureCtx::empty());
    assert!(html.contains(marker), "{marker} 缺失，实际输出为 {html}");
    assert_scripts(&assets, expected);
}

#[test]
fn standalone_controls_load_scripts_without_prior_navigation_or_suggestions() {
    check(
        MaskInput::make("phone", "999 9999 9999").unmasked(),
        "data-kxed-carrier",
        &[FORM],
    );
    check(PinInput::make("pin"), "data-livecell-pin", &[FORM]);
    check(
        NumberInput::make("n").step("0.5"),
        "data-kxed-number-step",
        &[FORM],
    );
    check(Cascader::make("region"), "data-livecell-cascader", &[FORM]);
    check(
        Cascader::make("region").options([CascaderOption::new("zj", "浙江").lazy()]),
        "kxedPicker(",
        &[FORM],
    );
    for value in ["", "杭", "无匹配"] {
        check(
            Autocomplete::make("city")
                .value(value)
                .suggestions([AutocompleteOption::new("杭州")]),
            "kxedPicker(",
            &[FORM],
        );
    }
    check(
        FileUpload::make("file"),
        "kxedUploadStatus(",
        &[COMPONENTS, UPLOAD],
    );
    check(Mentions::make("at"), "data-livecell-mentions", &[FORM]);
    check(RichText::make("body"), "kxedRichtext()", &[RICHTEXT]);
}

#[test]
fn browser_budget_form_collects_one_widget_bundle() {
    let form = Schema::new()
        .component(MaskInput::make("phone", "999 9999 9999").unmasked())
        .component(Cascader::make("region"))
        .component(NumberInput::make("quantity").step("0.5"))
        .component(
            TagsInput::make("tags")
                .tags(["a", "b"])
                .split_keys(["Enter"]),
        );
    let (_, assets) = Section::make("表单")
        .schema(form)
        .render_schema_with_assets(&ClosureCtx::empty());
    assert_scripts(&assets, &[FORM]);
    assert_eq!(
        assets
            .items()
            .iter()
            .filter(|asset| matches!(asset, crate::ViewAsset::Script { .. }))
            .count(),
        1
    );
}

#[test]
fn inactive_pickers_only_load_their_alpine_scope() {
    check(Cascader::make("region").readonly(), "kxedPicker(", &[FORM]);
    check(
        Autocomplete::make("city").disabled(),
        "kxedPicker(",
        &[FORM],
    );
    check(Mentions::make("at").readonly(), "<textarea", &[]);
}

#[test]
fn nested_editors_and_field_actions_keep_child_assets() {
    check(
        MarkdownEditor::make("body"),
        "data-kxed-tooltip-text",
        &[COMPONENTS, UI],
    );
    check(
        MarkdownEditor::make("body").without_toolbar(),
        "kxedMarkdown(",
        &[COMPONENTS],
    );

    let custom = crate::script!(remote: "https://example.test/hint.js");
    let field = TextInput::make("name").after_label((
        "说明",
        Action::make("first").label("确认"),
        Action::make("second")
            .modal_schema(Schema::new().component(MaskInput::make("phone", "9999").script(custom))),
    ));
    let errors = std::collections::BTreeMap::new();
    let state = crate::sdui::actions::modal_testing::open_state(&["second"]);
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let (html, assets) = field.render_schema_with_assets(&ctx);
    assert!(html.contains("说明") && html.contains("确认") && html.contains("data-kxed-carrier"));
    assert_scripts(&assets, &[COMPONENTS, FORM, UI]);
    let (_, reference) = render_with_assets(|sink| push_script(sink, custom));
    assert!(assets.items().contains(&reference.items()[0]));

    check(field.after_label("替换"), "替换", &[]);
}

#[test]
fn checkbox_bulk_scripts_follow_rendered_buttons_in_both_layouts() {
    let option = || CheckboxOption::new("one", "第一个");
    check(
        CheckboxList::make("roles").options([option()]),
        "type=\"checkbox\"",
        &[],
    );
    check(
        CheckboxList::make("roles")
            .bulk_toggleable()
            .options([option().disabled()]),
        "type=\"checkbox\"",
        &[],
    );
    check(
        CheckboxList::make("roles")
            .bulk_toggleable()
            .options([option()]),
        "kxedCheckboxBulk(",
        &[COMPONENTS],
    );
    check(
        CheckboxList::make("roles").bulk_toggleable().groups([
            CheckboxGroup::new("可读", [option()]),
            CheckboxGroup::new("可写", [CheckboxOption::new("two", "第二个")]),
        ]),
        "kxedCheckboxBulk(",
        &[COMPONENTS],
    );
}

/// 外壳写了组件名就必须带上脚本，否则页面上点不动；没写组件名的形态不多下载。
#[test]
fn local_state_scopes_bring_their_own_script() {
    check(Alert::info("提示"), "kxed-alert", &[]);
    check(Alert::info("提示").closable(), "kxedAlert()", &[COMPONENTS]);
    let row = || RepeaterItem::make("one");
    check(Repeater::make("rows").items([row()]), "one", &[]);
    check(
        Repeater::make("rows").items([row()]).collapsible(),
        "kxedCollectionItem({open: true})",
        &[COMPONENTS],
    );
    check(
        Builder::make("content")
            .blocks([BuilderBlock::make("one", "hero")])
            .collapsed(),
        "kxedCollectionItem({open: false})",
        &[COMPONENTS],
    );
    check(
        TextInput::make("pin").password(),
        "kxedReveal()",
        &[COMPONENTS],
    );
    check(
        TextInput::make("pin").password().revealable_if(false),
        "kxedReveal()",
        &[COMPONENTS],
    );
    check(SecretInput::make("key"), "kxedReveal()", &[COMPONENTS]);
    check(
        CheckboxList::make("roles")
            .searchable()
            .options([CheckboxOption::new("one", "第一个")]),
        "kxedOptionFilter()",
        &[COMPONENTS],
    );
    check(
        CheckboxList::make("roles")
            .searchable()
            .groups([CheckboxGroup::new(
                "可读",
                [CheckboxOption::new("one", "第一个")],
            )]),
        "kxedOptionFilter()",
        &[COMPONENTS],
    );
    let tabs = || Tabs::make("main").tabs([Tab::make("一")]);
    check(tabs(), "kxedTabs({active: 0})", &[COMPONENTS, UI]);
    check(tabs().persist_tab(), "role=\"tablist\"", &[UI]);
    check(Section::make("资料"), "kxed-section", &[]);
    check(
        Section::make("资料").collapsible(),
        "kxedFold()",
        &[COMPONENTS],
    );
    check(
        Collapse::make("faq").panel(CollapsePanel::make("one", "第一条")),
        "kxedFold()",
        &[COMPONENTS, UI],
    );
    check(ThemeSwitch::make(), "kxedThemeSwitch()", &[COMPONENTS, UI]);
}

#[test]
fn standalone_affordances_only_load_scripts_for_rendered_features() {
    check(
        Code::block("sample").copyable(),
        "data-livecell-copy",
        &[UI],
    );
    check(Code::block("").copyable(), "<pre", &[]);
    check(Code::inline("sample").copyable(), "<code", &[]);
    check(
        TextInput::make("n").value("1").copyable(),
        "data-livecell-copy",
        &[UI],
    );
    check(
        Infolist::make(json!({"id": "A"})).entry(TextEntry::make("id").copyable()),
        "data-livecell-copy",
        &[UI],
    );
    for copy in [true, false] {
        let config = if copy {
            JsonView::make()
        } else {
            JsonView::make().without_copy_paths()
        };
        let (html, assets) = render_json(&json!({"v": 1}), &config).render_with_assets();
        assert_eq!(html.contains("data-livecell-copy"), copy);
        assert_scripts(&assets, if copy { &[UI] } else { &[] });
    }

    check(
        SchemaNode::view(TimeDisplay::unix_secs(1)),
        "data-livecell-local-time",
        &[UI],
    );
    check(
        SchemaNode::view(TimeDisplay::unix_secs(1).utc()),
        "<time",
        &[],
    );
    check(
        HoverCard::raw_html("h", "<button>预览</button>"),
        "kxedHover(",
        &[COMPONENTS],
    );
    check(
        Avatar::make("A").src("/a.png"),
        "data-livecell-hide-broken",
        &[UI],
    );
    check(Avatar::make("A"), "role=\"img\"", &[]);
    check(
        Image::make("/a.png", "A"),
        "data-livecell-hide-broken",
        &[UI],
    );
    check(
        Action::make("save").keybinding("mod+s"),
        "data-livecell-shortcut",
        &[UI],
    );
    check(
        panel::HelpAction::make("说明"),
        "kxedDisclosure(",
        &[COMPONENTS],
    );
    check(ThemeSwitch::make(), "kxedMenu(", &[COMPONENTS, UI]);
    check(UserMenu::make("Ada"), "kxedMenu(", &[COMPONENTS, UI]);
    check(
        TenantSwitcher::make([TenantChoice::new("a", "A")]),
        "kxedMenu(",
        &[COMPONENTS, UI],
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn cached_scripts_match_direct_collection_after_mixed_inserts_and_clear(
        actions in prop::collection::vec((0usize..8, any::<bool>(), any::<bool>()), 1..96),
    ) {
        use crate::sdui::bundles::*;
        let scripts = [COMPONENTS, FORM, GRID, PASSKEY_SCRIPT, UPLOAD, UI, CLIENTS_SCRIPT, RICHTEXT];
        let pushers: [fn(&mut RenderSink<'_>); 8] = [
            push_sdui_components, push_form_widgets, push_table_grid, push_passkey,
            push_upload, push_ui_extras, push_clients, push_richtext,
        ];
        let collect = |use_cache: bool| render_with_assets(|sink| {
            for &(index, cached, clear) in &actions {
                if clear {
                    sink.assets.clear();
                }
                if cached && use_cache {
                    pushers[index](sink);
                } else {
                    push_script(sink, scripts[index]);
                }
            }
        }).1;
        prop_assert_eq!(collect(true), collect(false));
    }

    #[test]
    fn nested_asset_union_ignores_order_repetitions_and_hidden_controls(
        widgets in prop::collection::vec((0u8..4, any::<bool>()), 0..12),
    ) {
        let mut schema = Schema::new();
        let mut expected = Vec::new();
        for (index, (kind, enabled)) in widgets.into_iter().enumerate() {
            let name = format!("field_{index}");
            let (node, scripts): (_, &[Script]) = match kind {
                0 => (SchemaNode::component(MaskInput::make(name, "99").visible(enabled)), &[FORM]),
                1 => (SchemaNode::component(Cascader::make(name).visible(enabled)), &[FORM]),
                2 => (SchemaNode::component(MarkdownEditor::make(name).visible(enabled)), &[COMPONENTS, UI]),
                _ => (SchemaNode::component(TextInput::make(name).value("a").copyable_if(enabled)), &[UI]),
            };
            if enabled {
                expected.extend_from_slice(scripts);
            }
            schema = schema.component(node);
        }
        let (_, assets) = Section::make("资料").schema(schema).render_schema_with_assets(&ClosureCtx::empty());
        assert_scripts(&assets, &expected);
    }
}
