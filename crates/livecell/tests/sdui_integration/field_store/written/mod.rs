//! 读已有值再写新值的 SDUI 字段：点下页面渲染出的按钮（或上传通道发出的调用）之后，新值必须接在服务端合并视图里的已有值上，已有值来自组件 state 且 N=1 页面没有 store 快照。同一行的多个动作都取自首屏 HTML，即一次往返内在同一次渲染上先后操作。

mod collections;
mod single;

use kxed_livecell::sdui::*;
use serde_json::{json, Value};

type Render = fn(RenderCtx<'_>, &mut RenderSink<'_>);

#[derive(Clone)]
struct Page {
    state: Value,
    render: Render,
}

impl LiveComponent for Page {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Err(LiveError::not_found(format!("unexpected {}", event.target)))
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        kxed_livecell::Lazy::new(move |sink| {
            (self.render)(ctx, sink);
        })
    }

    fn schema_state(&self) -> Value {
        self.state.clone()
    }
}

/// 用户在页面上的一次操作。
enum Act {
    /// 点下按钮发出的调用。
    Click((String, Vec<Value>)),
    /// 在字段里输入，经 `field:` 更新写回。
    Type(&'static str, Value),
    /// 在首屏渲染出的控件里输入，按控件的 `data-livecell-model` 写回。
    Input(String, Value),
}

struct Row {
    name: &'static str,
    page: Page,
    /// 浏览器在首屏 HTML 上依次发出的操作。
    actions: fn(&str) -> Vec<Act>,
    /// 按列出的顺序依次出现在最终 HTML 里。
    present: &'static [&'static str],
    absent: &'static [&'static str],
}

fn file(name: &str) -> Value {
    json!({"token": format!("uploads/{name}"), "name": name, "content_type": "text/plain", "size": 1})
}

fn strip_comments(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 4..].find("-->") {
            rest = &rest[start + 4 + end + 3..];
        } else {
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

/// 浏览器点下按钮时发出的调用：锚点所在的 button 标签，或锚点之后的第一个 button 标签。
fn clicked(html: &str, anchor: &str) -> (String, Vec<Value>) {
    let clean = strip_comments(html);
    let html = clean.as_str();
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

/// 锚点所在控件标签上的 `data-livecell-model`，即浏览器输入后写回的目标。
fn model_of(html: &str, anchor: &str) -> String {
    let at = html
        .find(anchor)
        .unwrap_or_else(|| panic!("{anchor} missing\n{html}"));
    let open = html[..at].rfind('<').expect("tag start");
    let tag = &html[open..at + html[at..].find('>').expect("tag end")];
    let key = "data-livecell-model=\"";
    let from = tag
        .find(key)
        .unwrap_or_else(|| panic!("model missing in {tag}"))
        + key.len();
    tag[from..from + tag[from..].find('"').expect("attribute end")].to_string()
}

/// 锚点之后第一个 `aria-label` 为 `label` 的按钮，用来点某一条目里的某个动作。
fn clicked_in(html: &str, anchor: &str, label: &str) -> (String, Vec<Value>) {
    let at = html
        .find(anchor)
        .unwrap_or_else(|| panic!("{anchor} missing\n{html}"));
    clicked(&html[at..], &format!("aria-label=\"{label}\""))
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

#[tokio::test]
async fn read_then_write_fields_build_on_the_merged_value() {
    for row in single::rows().into_iter().chain(collections::rows()) {
        let runtime = LivecellRuntime::default();
        let page = row.page.clone();
        runtime.page("/written", move || page.clone()).unwrap();
        let mut page = runtime.test("/written", Viewer::anonymous()).await.unwrap();
        let name = row.name;
        let actions = (row.actions)(page.html());
        let mut html = String::new();
        for (step, act) in actions.into_iter().enumerate() {
            let reply = match act {
                Act::Click((method, params)) => page.call(&method, params).await.unwrap(),
                Act::Type(path, value) => page.set(path, value).sync().await.unwrap(),
                Act::Input(path, value) => page.set(path, value).sync().await.unwrap(),
            };
            assert_eq!(reply.error, None, "{name} {step}");
            html = page.html().to_owned();
        }
        let stripped = {
            let mut out = String::with_capacity(html.len());
            let mut rest = html.as_str();
            while let Some(start) = rest.find("<!--") {
                out.push_str(&rest[..start]);
                if let Some(end) = rest[start + 4..].find("-->") {
                    rest = &rest[start + 4 + end + 3..];
                } else {
                    rest = "";
                    break;
                }
            }
            out.push_str(rest);
            out
        };
        let mut cursor = 0;
        for expected in row.present {
            let found = stripped[cursor..].find(expected);
            let found = found.unwrap_or_else(|| panic!("{name}: {expected} missing\n{html}"));
            cursor += found + expected.len();
        }
        for unexpected in row.absent {
            assert!(
                !stripped.contains(unexpected),
                "{name}: {unexpected} still present\n{html}"
            );
        }
    }
}
