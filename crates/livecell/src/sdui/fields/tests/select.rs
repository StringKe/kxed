use crate::sdui::{Rule, Select, SelectOption, strip_kx_anchors};

#[test]
fn select_supports_local_and_remote_search_dynamic_options_and_pagination() {
    let local = Select::make("country")
        .options([SelectOption::new("ae", "United Arab Emirates")])
        .searchable()
        .render_to_string();
    assert!(!local.contains("<select"), "{local}");
    assert!(local.contains("x-model=\"search\""));
    assert!(local.contains("x-show=\"matches($el)\""), "{local}");
    assert!(local.contains("x-show=\"noMatch()\""), "{local}");

    let remote = Select::make("country")
        .options_with(|_| vec![SelectOption::new("gb", "United Kingdom")])
        .remote("countries.options")
        .search_value("uni")
        .loading(true)
        .has_more(true)
        .load_more_action("loadCountries")
        .live()
        .render_to_string();
    assert!(!remote.contains("<select"), "{remote}");
    assert!(remote.contains("data-livecell-model=\"field:country:search\""));
    assert!(remote.contains("data-livecell-click=\"loadCountries\""));
    assert!(remote.contains("data-kxed-say=\"\""), "{remote}");
    assert!(remote.contains("United Kingdom"));
    assert!(!remote.contains("x-show=\"matches"));
    assert!(!remote.contains("noMatch()"));
}

#[test]
fn select_without_options_says_so_instead_of_an_empty_panel() {
    let select = || Select::make("target").options([]);
    for empty in [
        select().render_to_string(),
        select().searchable().render_to_string(),
        select().searchable().multiple().render_to_string(),
    ] {
        assert!(empty.contains("kxed-empty-simple"), "{empty}");
        assert!(!empty.contains("No matching options"), "{empty}");
    }

    let loading = select().searchable().loading(true).render_to_string();
    assert!(!loading.contains("kxed-empty-simple"), "{loading}");

    let filled = Select::make("target")
        .options([SelectOption::new("a", "A")])
        .render_to_string();
    assert!(!filled.contains("kxed-select-empty"), "{filled}");
}

#[test]
fn single_searchable_select_collapses_into_a_trigger_with_a_dropdown() {
    let options = || {
        [
            SelectOption::new("ae", "United Arab Emirates"),
            SelectOption::new("gb", "United Kingdom"),
        ]
    };
    let html = Select::make("country")
        .label("Country")
        .options(options())
        .value("gb")
        .searchable()
        .render_to_string();
    assert!(html.contains("role=\"combobox\""));
    assert!(html.contains("aria-controls=\"country-listbox\""));
    assert!(html.contains("x-show=\"open\""));
    let trigger = &html[html.find("role=\"combobox\"").unwrap()..];
    assert!(trigger[..trigger.find("</div>").unwrap()].contains("United Kingdom"));

    let multiple = Select::make("countries")
        .options(options())
        .multiple()
        .searchable()
        .render_to_string();
    assert!(multiple.contains("role=\"combobox\""));
    assert!(multiple.contains("kxed-select-dropdown"));
    assert!(multiple.contains("x-show=\"open\""));
    assert!(multiple.contains("aria-multiselectable=\"true\""));
}

#[test]
fn single_select_shows_the_same_empty_placeholder_as_tree_select_unless_overridden() {
    let options = || [SelectOption::new("team", "Team")];
    let plain = Select::make("plan").options(options()).render_to_string();
    assert!(!plain.contains("<select"), "{plain}");
    assert!(!plain.contains("type=\"search\""), "{plain}");
    assert!(plain.contains("role=\"combobox\""), "{plain}");
    assert!(plain.contains("role=\"listbox\""), "{plain}");
    assert!(
        strip_kx_anchors(&plain).contains("kxed-tree-select-placeholder\">Not selected</span>"),
        "{plain}"
    );
    assert!(!plain.contains("data-kxed-value=\"\""), "{plain}");
    let custom = Select::make("plan")
        .options(options())
        .placeholder("Pick a plan")
        .render_to_string();
    assert!(
        strip_kx_anchors(&custom).contains("kxed-tree-select-placeholder\">Pick a plan</span>"),
        "{custom}"
    );
    assert!(!custom.contains("Not selected"), "{custom}");
    let multiple = Select::make("plan")
        .options(options())
        .multiple()
        .render_to_string();
    assert!(!multiple.contains("<select"), "{multiple}");
    assert!(!multiple.contains("type=\"search\""), "{multiple}");
    assert!(multiple.contains("role=\"combobox\""), "{multiple}");
    assert!(
        multiple.contains("aria-multiselectable=\"true\""),
        "{multiple}"
    );
    assert!(
        multiple.contains("data-livecell-value=\"array\""),
        "{multiple}"
    );
    assert!(!multiple.contains("kxed-select-option-empty"), "{multiple}");
}

#[test]
fn required_single_select_placeholder_cannot_be_chosen_again() {
    let select = || {
        Select::make("role")
            .options([SelectOption::new("admin", "Admin")])
            .placeholder("Pick a role")
    };
    let empty = strip_kx_anchors(&select().rules([Rule::required()]).render_to_string());
    assert!(!empty.contains("<select"), "{empty}");
    assert!(!empty.contains("kxed-select-option-empty"), "{empty}");
    assert!(!empty.contains("data-kxed-value=\"\""), "{empty}");
    assert!(
        empty.contains("kxed-tree-select-placeholder\">Pick a role</span>"),
        "{empty}"
    );
    let chosen = select().required().value("admin").render_to_string();
    assert!(!chosen.contains("kxed-select-option-empty"), "{chosen}");
    assert!(
        chosen.contains("data-livecell-selected-label=\"role\"")
            && chosen.contains("<!--kx:t-->Admin<!--/kx:t-->"),
        "{chosen}"
    );
    assert!(
        chosen.contains("aria-selected=\"true\" data-kxed-value=\"admin\""),
        "{chosen}"
    );
    let stale = strip_kx_anchors(&select().required().value("gone").render_to_string());
    assert!(!stale.contains("kxed-select-option-empty"), "{stale}");
    assert!(
        stale.contains("kxed-tree-select-placeholder\">Pick a role</span>"),
        "{stale}"
    );
    // 有默认值的可选单选没有「未选择」空项，也没有清除键；只有 clearable 才给清除键。
    let optional = select().value("admin").render_to_string();
    assert!(!optional.contains("data-kxed-value=\"\""), "{optional}");
    assert!(!optional.contains("kxed-select-clear"), "{optional}");
    assert!(
        optional.contains("aria-selected=\"true\" data-kxed-value=\"admin\""),
        "{optional}"
    );
    let clearable = select().clearable().value("admin").render_to_string();
    assert!(clearable.contains("kxed-select-clear"), "{clearable}");
    assert!(!clearable.contains("data-kxed-value=\"\""), "{clearable}");
}

#[cfg(feature = "fly")]
#[tokio::test]
async fn select_options_async_loads_concurrently_and_injects_into_render() {
    use crate::sdui::fields::select::async_options::{ASYNC_OPTIONS_KEY, load_schema_options};
    use crate::sdui::schema::ClosureCtx;
    use crate::sdui::{Language, RenderOperation, Schema, Viewer};
    use serde_json::{Map, Value};
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use tokio::sync::Barrier;

    let barrier = Arc::new(Barrier::new(2));
    let b1 = barrier.clone();
    let b2 = barrier.clone();

    let schema = Schema::new()
        .component(Select::make("dept").options_async(move |_viewer| {
            let b = b1.clone();
            async move {
                b.wait().await;
                Ok(vec![
                    SelectOption::new("eng", "Engineering")
                        .description("Core team")
                        .group("Tech"),
                ])
            }
        }))
        .component(Select::make("region").options_async(move |_viewer| {
            let b = b2.clone();
            async move {
                b.wait().await;
                Ok(vec![SelectOption::new("cn", "China").disabled()])
            }
        }));

    let viewer = Viewer::anonymous();
    let lang = Language::default();
    let loaded = load_schema_options(&schema, None, &viewer, &lang)
        .await
        .expect("concurrent load");
    let mut state = Map::new();
    state.insert(ASYNC_OPTIONS_KEY.to_string(), Value::Object(loaded));
    let state = Value::Object(state);
    let errors = BTreeMap::new();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = schema.render_to_string(&ctx);

    assert!(html.contains("Engineering"), "{html}");
    assert!(html.contains("Core team"), "{html}");
    assert!(html.contains("Tech"), "{html}");
    assert!(html.contains("China"), "{html}");
}

#[cfg(feature = "fly")]
#[tokio::test]
async fn select_options_async_skips_dollar_namespaces_unless_the_caller_keeps_one() {
    use crate::sdui::fields::select::async_options::load_schema_options;
    use crate::sdui::{Language, Schema, Viewer};

    let schema = Schema::new().component(
        Select::make("$scope.pick")
            .options_async(|_| async { Ok(vec![SelectOption::new("a", "Alpha")]) }),
    );
    let (viewer, lang) = (Viewer::anonymous(), Language::default());
    let skipped = load_schema_options(&schema, None, &viewer, &lang)
        .await
        .expect("load without namespace");
    assert!(skipped.is_empty(), "{skipped:?}");
    let kept = load_schema_options(&schema, Some("$scope"), &viewer, &lang)
        .await
        .expect("load with namespace");
    assert!(kept.contains_key("$scope.pick"), "{kept:?}");
}

#[cfg(feature = "fly")]
#[tokio::test]
async fn repeater_select_options_async_loads_on_empty_form_and_resolves_for_every_row() {
    use crate::sdui::fields::select::async_options::{ASYNC_OPTIONS_KEY, load_schema_options};
    use crate::sdui::fields::{FormEffect, Repeater, RepeaterColumn};
    use crate::sdui::schema::ClosureCtx;
    use crate::sdui::{Language, RenderOperation, Schema, Viewer};
    use serde_json::{Map, Value, json};
    use std::collections::BTreeMap;

    let schema = Schema::new()
        .component(
            Repeater::make("items").table([RepeaterColumn::new("Game").component(
                Select::make("game_id").options_async(|_viewer| async {
                    Ok(vec![
                        SelectOption::new("g1", "Star Quest"),
                        SelectOption::new("g2", "Neon Drift"),
                    ])
                }),
            )]),
        )
        .component(Repeater::make("tags").simple(|name| {
            Select::make(name.to_owned())
                .options_async(|_viewer| async { Ok(vec![SelectOption::new("hot", "Hot Tag")]) })
        }))
        .component(
            FormEffect::watch("target_key")
                .clear("invite_domain")
                .map_field(
                    "platform",
                    BTreeMap::from([("s1".into(), json!("igaming"))]),
                ),
        );

    let viewer = Viewer::anonymous();
    let lang = Language::default();
    let loaded = load_schema_options(&schema, None, &viewer, &lang)
        .await
        .expect("empty form must still collect repeater template async_options");
    assert!(loaded.contains_key("items.*.game_id"), "{loaded:?}");
    assert!(loaded.contains_key("tags.*"), "{loaded:?}");

    let mut state = Map::new();
    state.insert(ASYNC_OPTIONS_KEY.to_string(), Value::Object(loaded));
    state.insert(
        "items".to_string(),
        json!([{"id": "r0", "game_id": "g1"}, {"id": "r1", "game_id": "g2"}]),
    );
    state.insert("tags".to_string(), json!(["hot"]));
    let state = Value::Object(state);
    let errors = BTreeMap::new();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = schema.render_to_string(&ctx);

    assert!(html.contains("Star Quest"), "{html}");
    assert!(html.contains("Neon Drift"), "{html}");
    assert!(html.contains("Hot Tag"), "{html}");
    assert!(html.contains("data-kxed-form-effect="), "{html}");
    assert!(html.contains("x-data=\"kxedFormEffect()\""), "{html}");
}

#[cfg(feature = "fly")]
#[tokio::test]
async fn select_options_async_loads_inside_initially_hidden_layout_containers() {
    use crate::sdui::fields::select::async_options::{ASYNC_OPTIONS_KEY, load_schema_options};
    use crate::sdui::layouts::{Collapse, CollapsePanel, FusedGroup, Grid, Group, Section, Stack};
    use crate::sdui::schema::{ClosureCtx, Validator};
    use crate::sdui::{Language, RenderOperation, Schema, Viewer};
    use serde_json::{Map, Value, json};
    use std::collections::BTreeMap;

    let is_relay = |ctx: &ClosureCtx<'_>| {
        ctx.get("path")
            .and_then(Value::as_str)
            .is_some_and(|v| v == "private_relay")
    };

    let schema =
        Schema::new()
            .component(
                Section::make("Private").visible(is_relay).schema(
                    Schema::new().component(
                        Grid::make(1u8).schema(
                            Schema::new().component(
                                Select::make("private_tg_chat_id")
                                    .required()
                                    .visible(is_relay)
                                    .options_async(|_| async {
                                        Ok(vec![
                                            SelectOption::new("", "请选择已托管群组"),
                                            SelectOption::new("-1001", "Alpha Group"),
                                        ])
                                    }),
                            ),
                        ),
                    ),
                ),
            )
            .component(Group::make().visible(is_relay).schema(
                Schema::new().component(
                    Select::make("group_pick").options_async(|_| async {
                        Ok(vec![SelectOption::new("g1", "Group Opt")])
                    }),
                ),
            ))
            .component(Stack::make().visible(is_relay).schema(
                Schema::new().component(
                    Select::make("stack_pick").options_async(|_| async {
                        Ok(vec![SelectOption::new("s1", "Stack Opt")])
                    }),
                ),
            ))
            .component(FusedGroup::make().visible(is_relay).schema(
                Schema::new().component(
                    Select::make("fused_pick").options_async(|_| async {
                        Ok(vec![SelectOption::new("f1", "Fused Opt")])
                    }),
                ),
            ))
            .component(
                Collapse::make("extra").panel(
                    CollapsePanel::make("hidden_panel", "Hidden")
                        .visible(is_relay)
                        .schema(Schema::new().component(
                            Select::make("collapse_pick").options_async(|_| async {
                                Ok(vec![SelectOption::new("c1", "Collapse Opt")])
                            }),
                        )),
                ),
            );

    let viewer = Viewer::anonymous();
    let lang = Language::default();
    let loaded = load_schema_options(&schema, None, &viewer, &lang)
        .await
        .expect("load hidden container async_options");
    assert!(loaded.contains_key("private_tg_chat_id"), "{loaded:?}");
    assert!(loaded.contains_key("group_pick"), "{loaded:?}");
    assert!(loaded.contains_key("stack_pick"), "{loaded:?}");
    assert!(loaded.contains_key("fused_pick"), "{loaded:?}");
    assert!(loaded.contains_key("collapse_pick"), "{loaded:?}");

    // 隐藏状态下，容器内的必填字段不触发校验错误。
    let hidden_errors = Validator::from_schema(schema.clone()).run(&json!({"path": "direct"}));
    assert!(hidden_errors.is_empty(), "{hidden_errors:?}");

    // 切换条件为可见后，所有预加载选项直接渲染进对应下拉框。
    let mut state = Map::new();
    state.insert("path".to_string(), json!("private_relay"));
    state.insert(ASYNC_OPTIONS_KEY.to_string(), Value::Object(loaded));
    let state = Value::Object(state);
    let errors = BTreeMap::new();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = schema.render_to_string(&ctx);

    assert!(html.contains("请选择已托管群组"), "{html}");
    assert!(html.contains("Alpha Group"), "{html}");
    assert!(html.contains("Group Opt"), "{html}");
    assert!(html.contains("Stack Opt"), "{html}");
    assert!(html.contains("Fused Opt"), "{html}");
    assert!(html.contains("Collapse Opt"), "{html}");

    // 可见状态下，隐藏分节里的必填字段恢复正常校验。
    let visible_errors = Validator::from_schema(schema).run(&json!({"path": "private_relay"}));
    assert!(
        visible_errors.contains_key("private_tg_chat_id"),
        "{visible_errors:?}"
    );
}

#[cfg(feature = "fly")]
#[tokio::test]
async fn nested_hidden_groups_preload_their_select_options_before_validation() {
    use crate::sdui::fields::select::async_options::{ASYNC_OPTIONS_KEY, load_schema_options};
    use crate::sdui::layouts::Group;
    use crate::sdui::schema::{ClosureCtx, Validator};
    use crate::sdui::{Language, RenderOperation, Schema, Viewer};
    use serde_json::{Value, json};
    use std::collections::BTreeMap;
    let viewer = Viewer::anonymous();
    let shown = |ctx: &ClosureCtx<'_>| ctx.get("open").and_then(Value::as_bool) == Some(true);
    for depth in 1..=3 {
        let mut schema = Schema::new().component(Select::make("pick").required().options_async(
            move |_| async move {
                Ok((0..depth)
                    .map(|i| SelectOption::new(i.to_string(), format!("Entry {i}")))
                    .collect())
            },
        ));
        for _ in 0..depth {
            schema = Schema::new().component(Group::make().visible(shown).schema(schema));
        }
        let loaded = load_schema_options(&schema, None, &viewer, &Language::default())
            .await
            .unwrap();
        assert!(loaded.contains_key("pick"), "depth={depth}: {loaded:?}");
        let validator = Validator::from_schema(schema.clone());
        for open in [false, true] {
            let state = json!({"open":open,(ASYNC_OPTIONS_KEY):loaded});
            assert_eq!(validator.run(&state).contains_key("pick"), open);
            let errors = BTreeMap::new();
            let ctx =
                ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
            let html = schema.render_to_string(&ctx);
            for i in 0..depth {
                assert_eq!(html.contains(&format!("Entry {i}")), open, "{html}");
            }
        }
    }
}
