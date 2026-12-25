//! 上传、向导、日历翻月与多选：写回的是字段整值，新值接在应用时的合并值上。

use super::{Act, Page, Row, clicked, file, upload_appends};
use kxed_livecell::sdui::*;
use serde_json::json;

pub(super) fn rows() -> Vec<Row> {
    vec![
        Row {
            name: "FileUpload append",
            page: Page {
                state: json!({"docs": [file("a.txt")]}),
                render: |ctx, sink| {
                    sink.render(
                        ctx.render(
                            FileUpload::make("docs")
                                .unverified_tokens()
                                .multiple()
                                .keep_existing_files(),
                        ),
                    );
                },
            },
            actions: |html| vec![Act::Click(upload_appends(html))],
            present: &["a.txt", "b.txt"],
            absent: &[],
        },
        Row {
            name: "FileUpload removes two files clicked on one render",
            page: Page {
                state: json!({"docs": [file("a.txt"), file("b.txt"), file("c.txt")]}),
                render: |ctx, sink| {
                    sink.render(
                        ctx.render(FileUpload::make("docs").unverified_tokens().multiple()),
                    );
                },
            },
            actions: |html| {
                ["a", "b"]
                    .map(|name| {
                        let anchor = format!("data-livecell-key=\"file:docs:uploads/{name}.txt\"");
                        Act::Click(clicked(html, &anchor))
                    })
                    .into()
            },
            present: &["c.txt"],
            absent: &["a.txt", "b.txt"],
        },
        Row {
            name: "Wizard next from a declared step",
            page: Page {
                state: json!({}),
                render: |ctx, sink| {
                    sink.render(
                        ctx.render(
                            Wizard::make("flow").active(1_usize).steps([
                                Step::make("One")
                                    .schema(Schema::new().component(TextInput::make("one"))),
                                Step::make("Two")
                                    .schema(Schema::new().component(TextInput::make("two"))),
                                Step::make("Three")
                                    .schema(Schema::new().component(TextInput::make("three"))),
                            ]),
                        ),
                    );
                },
            },
            actions: |html| {
                vec![Act::Click(clicked(
                    html,
                    "data-livecell-click=\"$field.next\"",
                ))]
            },
            present: &["name=\"three\""],
            absent: &["name=\"two\""],
        },
        Row {
            name: "Wizard next on a blocked step, then the fix, lands on the next step",
            page: Page {
                state: json!({"flow": 1}),
                render: |ctx, sink| sink.render(ctx.render(checked_flow(0))),
            },
            actions: |html| {
                vec![
                    Act::Click(clicked(html, "data-livecell-click=\"$field.next\"")),
                    Act::Type("field:one", json!("filled")),
                ]
            },
            present: &["name=\"two\""],
            absent: &["name=\"three\"", "kxed-wizard-errors"],
        },
        Row {
            name: "Wizard back on a blocked step returns to the step before the shown one",
            page: Page {
                state: json!({"flow": 2}),
                render: |ctx, sink| sink.render(ctx.render(checked_flow(1))),
            },
            actions: |html| {
                vec![Act::Click(clicked(
                    html,
                    "data-livecell-click=\"$field.prev\"",
                ))]
            },
            present: &["name=\"one\""],
            absent: &["name=\"two\""],
        },
        Row {
            name: "Calendar previous then next on one render returns to the shown month",
            page: Page {
                state: json!({"due": "2026-05-10"}),
                render: |ctx, sink| sink.render(ctx.render(DatePicker::make("due").calendar())),
            },
            actions: |html| {
                ["Previous month", "Next month"]
                    .map(|label| Act::Click(clicked(html, &format!("aria-label=\"{label}\""))))
                    .into()
            },
            present: &[">May 2026</button>"],
            absent: &[">June 2026</span>"],
        },
        Row {
            name: "Select multiple toggles two options clicked on one render",
            page: Page {
                state: json!({}),
                render: |ctx, sink| {
                    sink.render(
                        ctx.render(
                            Select::make("langs")
                                .options([
                                    SelectOption::new("rust", "Rust"),
                                    SelectOption::new("go", "Go"),
                                    SelectOption::new("zig", "Zig"),
                                ])
                                .values(["rust"])
                                .multiple()
                                .searchable(),
                        ),
                    );
                },
            },
            actions: |html| {
                ["go", "zig"]
                    .map(|value| {
                        let anchor = format!("data-livecell-key=\"option:langs:{value}\"");
                        Act::Click(clicked(html, &anchor))
                    })
                    .into()
            },
            present: &["value=\"rust,go,zig\""],
            absent: &[],
        },
        Row {
            name: "Select multiple toggles one option",
            page: Page {
                state: json!({"langs": ["rust"]}),
                render: |ctx, sink| {
                    sink.render(
                        ctx.render(
                            Select::make("langs")
                                .options([
                                    SelectOption::new("rust", "Rust"),
                                    SelectOption::new("go", "Go"),
                                ])
                                .multiple()
                                .searchable(),
                        ),
                    );
                },
            },
            actions: |html| {
                vec![Act::Click(clicked(
                    html,
                    "data-livecell-key=\"option:langs:go\"",
                ))]
            },
            present: &["value=\"rust,go\""],
            absent: &[],
        },
        Row {
            name: "CheckboxList write keeps a stored value that is not among its options",
            page: Page {
                state: json!({"roles": ["admin", "legacy"]}),
                render: |ctx, sink| {
                    sink.render(ctx.render(CheckboxList::make("roles").options([
                        CheckboxOption::new("admin", "Admin"),
                        CheckboxOption::new("editor", "Editor"),
                    ])));
                    sink.render(ctx.render(observer("roles")));
                },
            },
            actions: |_| vec![Act::Type("field:roles", json!(["admin", "editor"]))],
            present: &["value=\"admin,legacy,editor\""],
            absent: &[],
        },
        Row {
            name: "Native multiple Select write keeps a stored value that is not among its options",
            page: Page {
                state: json!({"langs": ["rust", "cobol"]}),
                render: |ctx, sink| {
                    sink.render(
                        ctx.render(
                            Select::make("langs")
                                .options([
                                    SelectOption::new("rust", "Rust"),
                                    SelectOption::new("go", "Go"),
                                ])
                                .multiple(),
                        ),
                    );
                    sink.render(ctx.render(observer("langs")));
                },
            },
            actions: |_| vec![Act::Type("field:langs", json!(["go"]))],
            present: &["value=\"cobol,go\""],
            absent: &[],
        },
    ]
}

/// 可搜索多选的 hidden input 按逗号列出合并视图里的全部取值，用来观察整组选项写入之后的整值。
fn observer(name: &'static str) -> Select {
    Select::make(name).multiple().searchable()
}

/// 三步向导，`blocked` 那一步带一个必填字段；store 里的目标步越过它时向导停在那一步。
fn checked_flow(blocked: usize) -> Wizard {
    let steps = ["one", "two", "three"]
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            let step = Step::make(name).schema(Schema::new().component(TextInput::make(name)));
            if index == blocked {
                step.field(&TextInput::make(name).required())
            } else {
                step
            }
        });
    Wizard::make("flow").steps(steps)
}
