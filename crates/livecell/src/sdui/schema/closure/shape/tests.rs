use super::of;
use crate::sdui::{
    ClosureCtx, Collapse, CollapsePanel, Fieldset, FileUpload, FusedGroup, Grid, Group, Repeater,
    RepeaterItem, RichText, RouteSkeleton, Schema, Section, Stack, Surface, Tab, Tabs, TextInput,
    Textarea, Toggle,
};
use serde_json::json;

fn shape(schema: Schema) -> String {
    of(&schema, &json!({}))
}

fn forty_fields() -> Schema {
    (0..40).fold(Schema::new(), |schema, index| {
        schema.component(TextInput::make(format!("f{index}")))
    })
}

#[test]
fn sections_keep_their_columns_spans_and_field_heights() {
    let schema = Schema::new()
        .component(
            Section::make("Site")
                .columns(1)
                .columns_md(2)
                .child(FileUpload::make("logo"))
                .child(
                    Stack::make().schema(
                        Schema::new()
                            .component(TextInput::make("name").helper_text("Unique"))
                            .component(TextInput::make("url")),
                    ),
                )
                .child(Textarea::make("note").column_span_md(2)),
        )
        .component(
            Section::make("Text")
                .without_heading()
                .child(Toggle::make("on"))
                .child(RichText::make("body")),
        )
        .component(Fieldset::make("More").child(TextInput::make("tag")));
    assert_eq!(shape(schema), "s1..2(mg(i+i)a:..2)h(br)f(i)");
}

#[test]
fn a_grid_says_once_which_groups_it_holds_without_showing_them() {
    let group = || Schema::new().component(Section::make("Line").child(TextInput::make("qty")));
    let panels = |surface| {
        let panel = CollapsePanel::make("more", "More").schema(group());
        Schema::new().component(Collapse::make("more").surface(surface).panel(panel))
    };
    let lines = |item: fn(usize) -> String, schema: Schema| {
        let item = move |index| RepeaterItem::make(item(index)).schema(schema.clone());
        Repeater::make("lines").items((0..3).map(item))
    };
    let key: fn(usize) -> String = |index| format!("line-{index}");
    let within = |schema: Schema| shape(Schema::new().component(Grid::make(2).schema(schema)));

    let repeated = |schema| Schema::new().component(lines(key, schema));
    assert_eq!(within(repeated(group())), "g2(!sa)");
    assert_eq!(within(repeated(panels(Surface::Auto))), "g2(!d!sa)");
    assert_eq!(within(repeated(panels(Surface::Plain))), "g2(!sa)");
    assert_eq!(within(panels(Surface::Auto)), "g2(d(b:full!s))");
    // 表单样式只对顶层栅格按后代判断；已经画出分组的栅格也不必再说明。
    assert_eq!(shape(repeated(group())), "a");
    let shown = Schema::new().component(Section::make("Shown").schema(repeated(group())));
    assert_eq!(within(shown), "g2(s(a))");
}

#[test]
fn only_what_the_first_paint_shows_is_recorded() {
    let schema = Schema::new()
        .component(Tabs::make("lang").tabs([
            Tab::make("en").schema(Schema::new().component(TextInput::make("en"))),
            Tab::make("hi").schema(Schema::new().component(Textarea::make("hi"))),
        ]))
        .component(
            Section::make("Folded")
                .collapsed()
                .child(TextInput::make("folded")),
        )
        .component(
            TextInput::make("market").visible(|ctx: &ClosureCtx<'_>| ctx.get("kind").is_some()),
        )
        .component(Group::make())
        .component(Grid::make(2).child(TextInput::make("last")));
    assert_eq!(shape(schema.clone()), "t2(i)c()g2(i)");
    assert_eq!(
        of(&schema, &json!({ "kind": "paid" })),
        "t2(i)c()ig2(i)",
        "conditional fields follow the initial form value"
    );
}

#[test]
fn blocks_that_are_not_fields_never_pair_up_as_columns() {
    let schema = Schema::new()
        .component(FusedGroup::make().child(TextInput::make("code")))
        .component(
            FusedGroup::make()
                .column_span(2)
                .child(TextInput::make("tel")),
        )
        .component(
            Collapse::make("faq")
                .panels([CollapsePanel::make("a", "A"), CollapsePanel::make("b", "B")]),
        );
    assert_eq!(shape(schema), "g(i)g:2(i)d-(b:fullb:full)");
}

#[test]
fn containers_that_move_the_field_edge_say_how() {
    let look = |section: Section| shape(Schema::new().component(section));
    assert_eq!(look(Section::make("a").surface(Surface::Plain)), "s-()");
    let filled = Section::make("a").surface(Surface::Filled).compact();
    assert_eq!(look(filled.columns(2)), "s_~2()");
    let late = Grid::make(2).child(Section::make("Late").child(TextInput::make("last")));
    assert!(shape(forty_fields().component(late)).ends_with("ig2(s())"));
}

#[test]
fn only_titled_blocks_at_the_top_of_the_form_are_counted() {
    let titled = |schema: Schema| {
        let ctx = ClosureCtx::empty();
        super::observe_titled_blocks("", || {
            crate::sdui::render_with_assets(|sink| schema.render(&ctx, sink))
        })
        .1
    };
    let section = |name: &'static str| Section::make(name).child(TextInput::make(name));
    let tabs = || Tabs::make("t").tabs([Tab::make("a").schema(Schema::new())]);
    assert_eq!(titled(forty_fields().component(section("a"))), 1);
    let mixed = Schema::new()
        .component(Grid::make(2).child(section("a")).child(section("b")))
        .component(Fieldset::make("c").schema(Schema::new()))
        .component(section("d").collapsible())
        .component(tabs());
    assert_eq!(titled(mixed), 5);
    let uncounted = Schema::new()
        .component(section("a").child(section("b")))
        .component(section("c").without_heading())
        .component(section("d").surface(Surface::Plain))
        .component(tabs().compact())
        .component(
            Repeater::make("lines")
                .items([RepeaterItem::make("a").schema(Schema::new().component(section("e")))]),
        );
    assert_eq!(titled(uncounted), 1);

    let item = RepeaterItem::make("a").schema(Schema::new().component(TextInput::make("qty")));
    let lines = || {
        Repeater::make("lines")
            .section_items()
            .items([item.clone()])
    };
    assert_eq!(titled(Schema::new().component(lines())), 2);
    let nested = Schema::new().component(section("a").child(lines()));
    assert_eq!(titled(nested), 1);
    assert_eq!(shape(Schema::new().component(lines())), "s(i)s(i)");
}

#[test]
fn a_custom_form_page_declares_its_own_shape() {
    let schema =
        Schema::new().component(Section::make("Site").columns(2).child(Toggle::make("on")));
    assert_eq!(RouteSkeleton::form(&schema).token(), "form/s2(b)");
    assert_eq!(
        RouteSkeleton::form_with_tabs(4, &schema).token(),
        "form/p4s2(b)"
    );
}

#[test]
fn a_repeater_is_one_block_and_long_forms_stop_past_the_first_screen() {
    let items =
        Schema::new().component(Repeater::make("lines").items([
            RepeaterItem::make("a").schema(Schema::new().component(TextInput::make("qty"))),
        ]));
    assert_eq!(shape(items), "a");
    assert_eq!(shape(forty_fields()).len(), super::LEAF_LIMIT);
}
