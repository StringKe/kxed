use super::{Repeater, RepeaterColumn, strip_kx_anchors, with_state};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::table::ColumnAlign;
use crate::sdui::{SchemaComponentExt, TextInput};
use serde_json::json;

#[test]
fn table_mode_swaps_the_dom_and_keeps_item_scoped_field_names() {
    let state = json!({"rows": [{"id": "1"}]});
    let html = strip_kx_anchors(&with_state(state, |ctx: &ClosureCtx<'_>| {
        Repeater::make("rows")
            .table([
                RepeaterColumn::new("Email")
                    .component(TextInput::make("email").live())
                    .width_percent(60)
                    .mark_as_required(),
                RepeaterColumn::new("Role")
                    .component(TextInput::make("role"))
                    .align(ColumnAlign::End),
            ])
            .render_schema_to_string(ctx)
    }));
    assert!(
        html.contains("class=\"kxed-repeater kxed-repeater-table\""),
        "{html}"
    );
    assert!(
        html.contains("<div class=\"kxed-repeater-table-scroll\"><table><thead>")
            && html.contains("</tbody></table></div><button"),
        "only the table scrolls, the add button stays outside: {html}"
    );
    assert!(html.contains("style=\"width:60%\""), "{html}");
    assert_eq!(
        html.matches("style=\"text-align:end\"").count(),
        2,
        "both th and td should receive column alignment: {html}"
    );
    assert!(html.contains("class=\"kxed-required\""), "{html}");
    assert!(
        html.contains("data-livecell-model=\"field:rows.@1.email\""),
        "{html}"
    );
    assert!(html.contains("name=\"rows.0.role\""), "{html}");
}

#[test]
fn simple_mode_binds_controls_straight_to_array_indexes() {
    let html = with_state(
        json!({"emails": ["a@b.c", "d@e.f"]}),
        |ctx: &ClosureCtx<'_>| {
            Repeater::make("emails")
                .simple(|name: &str| TextInput::make(name).live())
                .render_schema_to_string(ctx)
        },
    );
    assert!(
        html.contains("class=\"kxed-repeater kxed-repeater-simple\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-model=\"field:emails.0\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-model=\"field:emails.1\""),
        "{html}"
    );
    assert!(html.contains("value=\"d@e.f\""), "{html}");
    assert!(
        html.contains("data-livecell-params=\"[&quot;emails&quot;,null]\""),
        "{html}"
    );
    assert!(!html.contains("aria-label=\"Clone "), "{html}");
}

#[test]
fn table_mode_gives_every_column_a_header_and_every_record_a_row() {
    let html = strip_kx_anchors(&with_state(
        json!({"rows": [{"id": "1"}, {"id": "2"}]}),
        |ctx: &ClosureCtx<'_>| {
            Repeater::make("rows")
                .table([
                    RepeaterColumn::new("Email").component(TextInput::make("email")),
                    RepeaterColumn::new("Role").component(TextInput::make("role")),
                ])
                .render_schema_to_string(ctx)
        },
    ));
    // 数据列的 <th> 只带 scope，动作列那一列另有 class，因此这条计数只落在声明的列上。
    assert_eq!(html.matches("<th scope=\"col\">").count(), 2, "{html}");
    assert!(html.contains("kxed-sr-only\">Actions</span>"), "{html}");
    assert_eq!(
        html.matches("class=\"kxed-repeater-row\"").count(),
        2,
        "{html}"
    );
    assert!(html.contains("name=\"rows.0.email\""), "{html}");
    assert!(html.contains("name=\"rows.1.role\""), "{html}");
    assert!(!html.contains("kxed-repeater-body"), "{html}");
}

#[test]
fn simple_mode_keeps_scalar_items_out_of_the_block_shape() {
    let html = with_state(json!({"emails": ["a@b.c"]}), |ctx: &ClosureCtx<'_>| {
        Repeater::make("emails")
            .simple(|name: &str| TextInput::make(name))
            .render_schema_to_string(ctx)
    });
    assert!(
        html.contains("class=\"kxed-repeater-simple-item\""),
        "{html}"
    );
    assert!(html.contains("name=\"emails.0\""), "{html}");
    assert!(!html.contains("name=\"emails.0.\""), "{html}");
    assert!(html.contains("aria-label=\"Remove Item 1\""), "{html}");
}

#[test]
fn compact_table_renders_dense_grid_headers_and_inline_editable_cells() {
    let html = with_state(
        json!({"tiers": [{"id": "t1", "threshold": "1000.00", "rate": "0.05"}]}),
        |ctx: &ClosureCtx<'_>| {
            Repeater::make("tiers")
                .compact_table([
                    RepeaterColumn::new("门槛金额")
                        .width_percent(50)
                        .align(ColumnAlign::End)
                        .mark_as_required()
                        .component(
                            crate::sdui::fields::MoneyInput::make("threshold")
                                .currency(kxed_utils::money::Currency::from_static("CNY")),
                        ),
                    RepeaterColumn::new("返佣比例")
                        .width_percent(30)
                        .align(ColumnAlign::End)
                        .component(TextInput::make("rate").live()),
                ])
                .render_schema_to_string(ctx)
        },
    );
    assert!(
        html.contains("class=\"kxed-repeater kxed-repeater-table kxed-repeater-compact\""),
        "{html}"
    );
    assert!(html.contains("kxed-repeater-compact-grid"), "{html}");
    assert!(html.contains("data-density=\"compact\""), "{html}");
    assert!(html.contains("data-kxed-compact-table=\"true\""), "{html}");
    assert!(html.contains("kxed-repeater-compact-cell"), "{html}");
    assert!(html.contains("data-label=\"门槛金额\""), "{html}");
    assert!(html.contains("style=\"text-align:end\""), "{html}");
    assert!(html.contains("name=\"tiers.0.threshold\""), "{html}");
    assert!(
        html.contains("data-livecell-model=\"field:tiers.@t1.rate\""),
        "{html}"
    );
}

#[test]
fn every_layout_offers_a_drag_handle_per_row_only_when_rows_can_move() {
    let state = |rows: usize, simple: bool| {
        let items: Vec<_> = (1..=rows)
            .map(|id| match simple {
                true => json!(format!("v{id}")),
                false => json!({"id": id.to_string()}),
            })
            .collect();
        json!({ "rows": items })
    };
    let layouts: [(bool, fn() -> Repeater); 3] = [
        (false, || {
            Repeater::make("rows")
                .schema(crate::sdui::Schema::new().component(TextInput::make("title")))
        }),
        (false, || {
            Repeater::make("rows")
                .table([RepeaterColumn::new("Email").component(TextInput::make("email"))])
        }),
        (true, || {
            Repeater::make("rows").simple(|name: &str| TextInput::make(name))
        }),
    ];
    for (simple, make) in layouts {
        let render = |rows, repeater: Repeater| {
            with_state(state(rows, simple), |ctx: &ClosureCtx<'_>| {
                repeater.render_schema_to_string(ctx)
            })
        };
        let html = render(2, make());
        assert!(
            html.contains("data-livecell-reorder=\"$field.reorder\""),
            "{html}"
        );
        assert_eq!(
            html.matches("class=\"kxed-repeater-drag\"").count(),
            2,
            "{html}"
        );
        for index in 0..2 {
            let row = format!("data-livecell-reorder-index=\"{index}\"");
            let params = format!("data-livecell-reorder-params=\"[&quot;rows&quot;,{index},0");
            assert!(html.contains(&row) && html.contains(&params), "{html}");
        }
        // 首行的上移、末行的下移禁用而不省掉，各行按钮列位一致。
        let steps: Vec<(bool, bool)> = html
            .split("<button")
            .skip(1)
            .filter_map(|rest| rest.split_once('>').map(|(tag, _)| tag))
            .filter(|tag| tag.contains("aria-label=\"Move "))
            .map(|tag| (tag.contains("Move up"), tag.contains(" disabled")))
            .collect();
        assert_eq!(
            steps,
            [(true, true), (false, false), (true, false), (false, true)],
            "{html}"
        );
        for still in [render(2, make().without_reordering()), render(1, make())] {
            assert!(!still.contains("data-livecell-reorder"), "{still}");
            assert!(!still.contains("kxed-repeater-drag"), "{still}");
            assert!(!still.contains("aria-label=\"Move "), "{still}");
        }
    }
}

#[test]
fn only_a_repeater_with_an_item_template_offers_the_add_button() {
    let fields = || crate::sdui::Schema::new().component(TextInput::make("email"));
    let add = "data-livecell-click=\"$field.add\"";
    for count in [1usize, 2, 4] {
        for max in [count, count + 1] {
            let make =
                || {
                    Repeater::make("members")
                        .items((0..count).map(|i| {
                            super::RepeaterItem::make(format!("member{i}")).schema(fields())
                        }))
                        .max_items(max)
                };
            let fixed = make().render_to_string();
            assert!(!fixed.contains(add), "{fixed}");
            let templated = make().schema(fields()).render_to_string();
            assert_eq!(templated.contains(add), count < max, "{templated}");
            let custom = make().add_action("invite").render_to_string();
            assert_eq!(
                custom.contains("data-livecell-click=\"invite\""),
                count < max,
                "{custom}"
            );
            assert!(!custom.contains(add), "{custom}");
        }
    }
}

#[test]
fn table_mode_omits_actions_column_when_no_row_actions_exist() {
    let html = strip_kx_anchors(&with_state(
        json!({"rows": [{"id": "1"}]}),
        |ctx: &ClosureCtx<'_>| {
            Repeater::make("rows")
                .table([RepeaterColumn::new("Email").component(TextInput::make("email"))])
                .min_items(1)
                .without_reordering()
                .render_schema_to_string(ctx)
        },
    ));
    assert!(!html.contains("kxed-repeater-table-head"), "{html}");
    assert!(!html.contains("kxed-repeater-actions"), "{html}");
    assert_eq!(html.matches("<th ").count(), 1, "{html}");
    assert_eq!(html.matches("<td ").count(), 1, "{html}");
}

#[test]
fn collecting_render_records_inline_fields_across_all_three_layouts() {
    let collect = |state: serde_json::Value, build: &dyn Fn(&ClosureCtx<'_>)| -> Vec<String> {
        let names = std::sync::Mutex::new(Vec::new());
        with_state(state, |ctx: &ClosureCtx<'_>| {
            let collector = crate::sdui::schema::nested::Collector::default();
            let collecting = ctx.collecting_into(&collector);
            build(&collecting);
            *names.lock().unwrap() = collector
                .into_inner()
                .unwrap()
                .into_iter()
                .map(|entry| entry.name)
                .collect();
            String::new()
        });
        names.into_inner().unwrap()
    };

    let simple = collect(json!({"emails": ["a@b.c", "d@e.f"]}), &|ctx| {
        let _ = Repeater::make("emails")
            .simple(|name: &str| TextInput::make(name))
            .render_schema_to_string(ctx);
    });
    assert_eq!(simple, ["emails", "emails.0", "emails.1"]);

    let table = collect(json!({"rows": [{"id": "1"}]}), &|ctx| {
        let _ = Repeater::make("rows")
            .table([
                RepeaterColumn::new("Email").component(TextInput::make("email")),
                RepeaterColumn::new("Role").component(TextInput::make("role")),
            ])
            .render_schema_to_string(ctx);
    });
    assert_eq!(table, ["rows", "rows.0.email", "rows.0.role"]);

    let stacked = collect(json!({"cards": [{"id": "1"}, {"id": "2"}]}), &|ctx| {
        let _ = Repeater::make("cards")
            .schema(crate::sdui::Schema::new().component(TextInput::make("title")))
            .render_schema_to_string(ctx);
    });
    assert_eq!(stacked, ["cards", "cards.0.title", "cards.1.title"]);
}

#[test]
fn json_string_hydrates_json_array_string_and_dehydrates_back_to_string() {
    use crate::sdui::{Dehydrator, Schema, Validator};

    let build = || {
        Repeater::make("tiers")
            .json_string()
            .schema(Schema::new().component(TextInput::make("title").trim()))
            .min_items(1)
    };
    let state = json!({"tiers": "[{\"title\":\"Bronze\"},{\"title\":\"Gold\"}]"});
    let html = with_state(state.clone(), |ctx: &ClosureCtx<'_>| {
        build().render_schema_to_string(ctx)
    });
    assert!(html.contains("name=\"tiers.0.title\""), "{html}");
    assert!(html.contains("value=\"Bronze\""), "{html}");
    assert!(html.contains("name=\"tiers.1.title\""), "{html}");
    assert!(html.contains("value=\"Gold\""), "{html}");

    let schema = Schema::new().component(build());
    let validator = Validator::from_schema(schema.clone());
    assert!(validator.run(&state).is_empty());
    assert!(validator.run(&json!({"tiers": "[]"})).contains_key("tiers"));

    let dehydrator = Dehydrator::from_schema(schema);
    let submitted = json!({
        "tiers": [
            {"title": "  Silver  ", "extra": "dropped"},
            {"title": " Platinum "}
        ]
    });
    let out = dehydrator.apply(&submitted);
    assert_eq!(
        out,
        json!({"tiers": "[{\"title\":\"Silver\"},{\"title\":\"Platinum\"}]"})
    );
    assert_eq!(
        dehydrator.apply(&json!({"tiers": []})),
        json!({"tiers": "[]"})
    );
    assert_eq!(dehydrator.apply(&json!({})), json!({"tiers": "[]"}));

    let simple_schema = Schema::new().component(
        Repeater::make("urls")
            .simple(|name: &str| TextInput::make(name).trim())
            .json_string(),
    );
    let simple_html = with_state(
        json!({"urls": "[\"https://a.test\",\"https://b.test\"]"}),
        |ctx: &ClosureCtx<'_>| simple_schema.render_schema_to_string(ctx),
    );
    assert!(
        simple_html.contains("value=\"https://a.test\""),
        "{simple_html}"
    );
    assert!(
        simple_html.contains("value=\"https://b.test\""),
        "{simple_html}"
    );
    assert_eq!(
        Dehydrator::from_schema(simple_schema)
            .apply(&json!({"urls": ["  https://a.test  ", "https://b.test"]})),
        json!({"urls": "[\"https://a.test\",\"https://b.test\"]"})
    );
}
