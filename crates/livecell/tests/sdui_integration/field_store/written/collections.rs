//! 集合条目与日期时间：按钮发相对操作和条目身份，同一次渲染上的第二次点击仍落在它渲染时的那一条上，复制与选日取应用那一刻的权威值。

use super::{Act, Page, Row, clicked, clicked_in, model_of};
use kxed_livecell::sdui::*;
use serde_json::json;

fn members() -> serde_json::Value {
    json!({"members": [
        {"id": "1", "email": "a@x"},
        {"id": "2", "email": "b@x"},
        {"id": "3", "email": "c@x"},
    ]})
}

fn repeater() -> Repeater {
    Repeater::make("members").schema(Schema::new().component(TextInput::make("email")))
}

fn builder() -> Builder {
    Builder::make("content").types([BuilderType::new("hero", "Hero")
        .schema(Schema::new().component(TextInput::make("headline")))])
}

/// 在每个 `anchor` 所在条目里按下标签为对应 `label` 的按钮。
fn each(html: &str, clicks: &[(&str, &str)]) -> Vec<Act> {
    clicks
        .iter()
        .map(|(anchor, label)| Act::Click(clicked_in(html, anchor, label)))
        .collect()
}

pub(super) fn rows() -> Vec<Row> {
    vec![
        Row {
            name: "Repeater removes two items clicked on one render",
            page: Page {
                state: members(),
                render: |ctx, sink| sink.render(ctx.render(repeater())),
            },
            actions: |html| {
                each(
                    html,
                    &[
                        ("repeater:members:1\"", "Remove Item 1"),
                        ("repeater:members:2\"", "Remove Item 2"),
                    ],
                )
            },
            present: &["value=\"c@x\""],
            absent: &["value=\"a@x\"", "value=\"b@x\""],
        },
        Row {
            name: "Repeater moves two items down on one render, each by one from where it is",
            page: Page {
                state: members(),
                render: |ctx, sink| sink.render(ctx.render(repeater())),
            },
            actions: |html| {
                each(
                    html,
                    &[
                        ("repeater:members:1\"", "Move down Item 1"),
                        ("repeater:members:2\"", "Move down Item 2"),
                    ],
                )
            },
            present: &["value=\"a@x\"", "value=\"b@x\"", "value=\"c@x\""],
            absent: &[],
        },
        Row {
            name: "Repeater input after removing the item before it stays on its own item",
            page: Page {
                state: members(),
                render: |ctx, sink| {
                    sink.render(
                        ctx.render(
                            Repeater::make("members")
                                .schema(Schema::new().component(TextInput::make("email").live())),
                        ),
                    );
                },
            },
            actions: |html| {
                vec![
                    Act::Click(clicked_in(html, "repeater:members:1\"", "Remove Item 1")),
                    Act::Input(model_of(html, "value=\"b@x\""), json!("typed@x")),
                ]
            },
            present: &["value=\"typed@x\"", "value=\"c@x\""],
            absent: &["value=\"a@x\"", "value=\"b@x\""],
        },
        Row {
            name: "Nested Repeater add after removing the outer item before it lands on its own outer item",
            page: Page {
                state: json!({"members": [
                    {"id": "1", "email": "a@x", "phones": [{"id": "p1", "number": "111"}]},
                    {"id": "2", "email": "b@x", "phones": [{"id": "p2", "number": "222"}]},
                ]}),
                render: |ctx, sink| {
                    let phones = Repeater::make("phones")
                        .schema(Schema::new().component(TextInput::make("number")));
                    sink.render(
                        ctx.render(
                            Repeater::make("members").schema(
                                Schema::new()
                                    .component(TextInput::make("email"))
                                    .component(phones),
                            ),
                        ),
                    );
                },
            },
            actions: |html| {
                let second = &html[html.find("value=\"222\"").expect("second member phone")..];
                vec![
                    Act::Click(clicked_in(html, "repeater:members:1\"", "Remove Item 1")),
                    Act::Click(clicked(second, "data-livecell-click=\"$field.add\"")),
                ]
            },
            present: &[
                "value=\"b@x\"",
                "repeater:members.0.phones:p2\"",
                "repeater:members.0.phones:",
            ],
            absent: &["value=\"a@x\"", "repeater:members.1"],
        },
        Row {
            name: "Repeater clone after an edit copies the edited value",
            page: Page {
                state: json!({"members": [{"id": "1", "email": "a@x"}]}),
                render: |ctx, sink| sink.render(ctx.render(repeater().cloneable())),
            },
            actions: |html| {
                vec![
                    Act::Type("field:members.0.email", json!("edited@x")),
                    Act::Click(clicked_in(html, "repeater:members:1\"", "Clone Item 1")),
                ]
            },
            present: &["value=\"edited@x\"", "value=\"edited@x\""],
            absent: &["value=\"a@x\""],
        },
        Row {
            name: "Builder removes two blocks clicked on one render",
            page: Page {
                state: json!({"content": [
                    {"id": "1", "kind": "hero", "headline": "h1"},
                    {"id": "2", "kind": "hero", "headline": "h2"},
                    {"id": "3", "kind": "hero", "headline": "h3"},
                ]}),
                render: |ctx, sink| sink.render(ctx.render(builder())),
            },
            actions: |html| {
                each(
                    html,
                    &[
                        ("builder:content:1\"", "Remove Hero"),
                        ("builder:content:2\"", "Remove Hero"),
                    ],
                )
            },
            present: &["value=\"h3\""],
            absent: &["value=\"h1\"", "value=\"h2\""],
        },
        Row {
            name: "Builder clone after an edit copies the edited block",
            page: Page {
                state: json!({"content": [{"id": "9", "kind": "hero", "headline": "Ship"}]}),
                render: |ctx, sink| sink.render(ctx.render(builder().cloneable())),
            },
            actions: |html| {
                vec![
                    Act::Type("field:content.0.headline", json!("Shipped")),
                    Act::Click(clicked_in(html, "builder:content:9\"", "Clone Hero")),
                ]
            },
            present: &["value=\"Shipped\"", "value=\"Shipped\""],
            absent: &["value=\"Ship\""],
        },
        Row {
            name: "KeyValue removes two rows clicked on one render",
            page: Page {
                state: json!({"headers": [
                    {"key": "ka", "value": "va"},
                    {"key": "kb", "value": "vb"},
                    {"key": "kc", "value": "vc"},
                ]}),
                render: |ctx, sink| sink.render(ctx.render(KeyValue::make("headers"))),
            },
            actions: |html| {
                each(
                    html,
                    &[("value=\"ka\"", "Remove ka"), ("value=\"kb\"", "Remove kb")],
                )
            },
            present: &["value=\"kc\""],
            absent: &["value=\"ka\"", "value=\"kb\""],
        },
        Row {
            name: "KeyValue removes the row whose key was just edited on the same render",
            page: Page {
                state: json!({"headers": [
                    {"key": "ka", "value": "va"},
                    {"key": "kb", "value": "vb"},
                ]}),
                render: |ctx, sink| sink.render(ctx.render(KeyValue::make("headers"))),
            },
            actions: |html| {
                vec![
                    Act::Type("field:headers.0.key", json!("kz")),
                    Act::Click(clicked_in(html, "value=\"ka\"", "Remove ka")),
                ]
            },
            present: &["value=\"kb\""],
            absent: &["value=\"kz\"", "value=\"ka\"", "value=\"va\""],
        },
        Row {
            name: "TagsInput removes two tags clicked on one render",
            page: Page {
                state: json!({"tags": ["a", "b", "c"]}),
                render: |ctx, sink| sink.render(ctx.render(TagsInput::make("tags"))),
            },
            actions: |html| {
                [">a<button", ">b<button"]
                    .map(|tag| Act::Click(clicked(html, tag)))
                    .into()
            },
            present: &[">c<button"],
            absent: &[">a<button", ">b<button"],
        },
        Row {
            name: "TagsInput removes the tag it renders",
            page: Page {
                state: json!({"tags": ["a", 7, "b"]}),
                render: |ctx, sink| sink.render(ctx.render(TagsInput::make("tags"))),
            },
            actions: |html| vec![Act::Click(clicked(html, ">b<button"))],
            present: &[">a<button"],
            absent: &[">b<button"],
        },
        Row {
            name: "DateTime day pick after a time edit keeps the edited time",
            page: Page {
                state: json!({"at": "2026-02-11T09:30"}),
                render: |ctx, sink| sink.render(ctx.render(DateTimePicker::make("at").calendar())),
            },
            actions: |html| {
                vec![
                    Act::Type("field:at", json!("2026-02-11T14:45")),
                    Act::Click(clicked(html, "&quot;2026-02-20&quot;")),
                ]
            },
            present: &["2026-02-20T14:45"],
            absent: &["2026-02-20T09:30", "value=\"2026-02-11T14:45\""],
        },
    ]
}
