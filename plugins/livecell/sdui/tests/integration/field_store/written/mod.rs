//! 读已有值再写新值的 SDUI 字段：点下页面渲染出的按钮（或上传通道发出的调用）之后，
//! 新值必须接在服务端合并视图里的已有值上，已有值来自组件 state 且 N=1 页面没有 store 快照。
//! 同一行的多个动作都取自首屏 HTML，即一次往返内在同一次渲染上先后操作。

mod collections;
mod single;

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
        Box::pin(async move { Err(LiveError::not_found(format!("unexpected {}", event.target))) })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        (self.render)(context)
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
        let viewer = Viewer::anonymous();
        let mounted = runtime
            .mount("/written", None, viewer.clone())
            .await
            .unwrap();
        let name = row.name;
        let mut revision = mounted.revision;
        let mut response = None;
        for (step, act) in (row.actions)(mounted.html.__rendered())
            .into_iter()
            .enumerate()
        {
            let id = format!("{name} {step}");
            let message = match act {
                Act::Click((method, params)) => {
                    let mut message = call(&mounted, &id, &method, params);
                    message.revision = revision;
                    message
                }
                Act::Type(path, value) => patch(&mounted, revision, &id, path, value),
                Act::Input(path, value) => patch(&mounted, revision, &id, &path, value),
            };
            let sent = runtime.handle(message, &viewer).await.unwrap();
            assert_eq!(sent.error, None, "{name} {step}");
            revision = sent.revision;
            response = Some(sent);
        }
        let response = response.expect("every row acts at least once");
        let html = morph_html(&response);
        let mut cursor = 0;
        for expected in row.present {
            let found = html[cursor..].find(expected);
            let found = found.unwrap_or_else(|| panic!("{name}: {expected} missing\n{html}"));
            cursor += found + expected.len();
        }
        for unexpected in row.absent {
            assert!(
                !html.contains(unexpected),
                "{name}: {unexpected} still present\n{html}"
            );
        }
    }
}
