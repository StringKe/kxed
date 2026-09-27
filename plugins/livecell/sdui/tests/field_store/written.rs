//! 读已有值再写新值的 SDUI 字段：点下页面渲染出的按钮（或上传通道发出的调用）之后，
//! 新值必须接在服务端合并视图里的已有值上，已有值来自组件 state 且 N=1 页面没有 store 快照。

use super::support::*;
use kxed_livecell_sdui::*;
use serde_json::{json, Value};

type Render = fn(RenderContext<'_>) -> Html;

#[derive(Clone)]
struct Page {
    state: Value,
    render: Render,
}

impl LiveComponent for Page {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move { Err(format!("unexpected {}", event.target)) })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        (self.render)(context)
    }

    fn schema_state(&self) -> Value {
        self.state.clone()
    }
}

struct Row {
    name: &'static str,
    page: Page,
    /// 浏览器在首屏 HTML 上发出的调用。
    action: fn(&str) -> (String, Vec<Value>),
    present: &'static [&'static str],
    absent: &'static [&'static str],
}

fn file(name: &str) -> Value {
    json!({"token": format!("uploads/{name}"), "name": name, "content_type": "text/plain", "size": 1})
}

/// 浏览器点下按钮时发出的调用：锚点所在的 button 标签，或锚点之后的第一个 button 标签。
fn clicked(html: &str, anchor: &str) -> (String, Vec<Value>) {
    let at = html
        .find(anchor)
        .unwrap_or_else(|| panic!("{anchor} missing\n{html}"));
    let open = html[..at].rfind('<').expect("tag start");
    let start = if html[open..].starts_with("<button") {
        open
    } else {
        at + html[at..].find("<button").expect("button after anchor")
    };
    let tag = &html[start..start + html[start..].find('>').expect("tag end")];
    let attribute = |name: &str| {
        let key = format!("{name}=\"");
        let from = tag
            .find(&key)
            .unwrap_or_else(|| panic!("{name} missing in {tag}"))
            + key.len();
        let to = from + tag[from..].find('"').expect("attribute end");
        tag[from..to]
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&amp;", "&")
    };
    let params = serde_json::from_str(&attribute("data-livecell-params")).expect("params json");
    (attribute("data-livecell-click"), params)
}

fn upload_appends(html: &str) -> (String, Vec<Value>) {
    assert!(
        html.contains("data-livecell-upload=\"field:docs\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-upload-mode=\"append\""),
        "{html}"
    );
    (
        FIELD_APPEND.to_string(),
        vec![json!("docs"), json!([file("b.txt")])],
    )
}

fn rows() -> Vec<Row> {
    vec![
        Row {
            name: "FileUpload append",
            page: Page {
                state: json!({"docs": [file("a.txt")]}),
                render: |context| {
                    context.render(FileUpload::make("docs").multiple().append_files())
                },
            },
            action: upload_appends,
            present: &["a.txt", "b.txt"],
            absent: &[],
        },
        Row {
            name: "Wizard next from a declared step",
            page: Page {
                state: json!({}),
                render: |context| {
                    context.render(
                        Wizard::make("flow").active(1_usize).steps([
                            Step::make("One")
                                .schema(Schema::new().component(TextInput::make("one"))),
                            Step::make("Two")
                                .schema(Schema::new().component(TextInput::make("two"))),
                            Step::make("Three")
                                .schema(Schema::new().component(TextInput::make("three"))),
                        ]),
                    )
                },
            },
            action: |html| clicked(html, "data-livecell-click=\"$field.next\""),
            present: &["name=\"three\""],
            absent: &["name=\"two\""],
        },
        Row {
            name: "Select multiple toggles one option",
            page: Page {
                state: json!({"langs": ["rust"]}),
                render: |context| {
                    context.render(
                        Select::make("langs")
                            .options([
                                SelectOption::new("rust", "Rust"),
                                SelectOption::new("go", "Go"),
                            ])
                            .multiple()
                            .searchable(),
                    )
                },
            },
            action: |html| clicked(html, "data-livecell-key=\"option:langs:go\""),
            present: &["value=\"rust,go\""],
            absent: &[],
        },
        Row {
            name: "TagsInput removes the chip it renders",
            page: Page {
                state: json!({"tags": ["a", 7, "b"]}),
                render: |context| context.render(TagsInput::make("tags")),
            },
            action: |html| clicked(html, ">b<button"),
            present: &[">a<button"],
            absent: &[">b<button"],
        },
    ]
}

#[tokio::test]
async fn read_then_write_fields_build_on_the_merged_value() {
    for row in rows() {
        let runtime = LivecellRuntime::default();
        let page = row.page.clone();
        runtime.page("/written", move || page.clone()).unwrap();
        let viewer = Viewer::anonymous();
        let mounted = runtime
            .mount("/written", None, viewer.clone())
            .await
            .unwrap();
        let (method, params) = (row.action)(mounted.html.as_str());
        let response = runtime
            .handle(call(&mounted, row.name, &method, params), &viewer)
            .await
            .unwrap();
        let name = row.name;
        assert_eq!(response.error, None, "{name}");
        let html = morph_html(&response);
        for expected in row.present {
            assert!(
                html.contains(expected),
                "{name}: {expected} missing\n{html}"
            );
        }
        for unexpected in row.absent {
            assert!(
                !html.contains(unexpected),
                "{name}: {unexpected} still present\n{html}"
            );
        }
    }
}
