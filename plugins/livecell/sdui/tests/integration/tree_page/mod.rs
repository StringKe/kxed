//! 树与 TreeSelect 在真实 `LivecellRuntime` 上的往返合同：懒加载经事件取数、勾选联动写回 store、
//! 伪造的 store 写入被过滤成树里存在的 id，以及换进程重挂后展开状态从快照读回。

use kxed_livecell_sdui::*;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

mod state;

type Calls = Arc<Mutex<Vec<String>>>;

fn files_state(calls: Calls) -> TreeState {
    TreeState::new(
        "files",
        [
            TreeNode::new("docs", "Docs").children([
                TreeNode::new("readme", "Readme").leaf(),
                TreeNode::new("guide", "Guide").leaf(),
            ]),
            TreeNode::new("src", "Src").lazy(),
            TreeNode::new("broken", "Broken").lazy(),
        ],
    )
    .checkable()
    .loader(tree_loader(move |parent: String, _viewer: Viewer| {
        let calls = calls.clone();
        async move {
            calls.lock().expect("calls lock").push(parent.clone());
            match parent.as_str() {
                "src" => Ok(vec![
                    TreeNode::new("main", "main.rs").leaf(),
                    TreeNode::new("lib", "lib.rs").leaf(),
                ]),
                _ => Err(TreeError::new("Folder is unavailable")),
            }
        }
    }))
}

struct FilesPage {
    tree: TreeState,
}

impl LiveComponent for FilesPage {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            self.tree.handle(&event, context).await;
            Ok(())
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        context.render(Tree::make(&self.tree).label("Files"))
    }
}

struct CategoryPage {
    tree: TreeState,
}

impl LiveComponent for CategoryPage {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            let select = TreeSelect::make("category", &self.tree);
            select.handle(&mut self.tree, &event, context).await;
            Ok(())
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        context.render(TreeSelect::make("category", &self.tree).label("Category"))
    }
}

fn runtime(calls: Calls) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.recovery(true);
    runtime
        .page("/files", move || FilesPage {
            tree: files_state(calls.clone()),
        })
        .unwrap();
    runtime
        .page("/category", || CategoryPage {
            tree: TreeState::new(
                "category",
                [TreeNode::new("a", "Alpha"), TreeNode::new("b", "Beta")],
            ),
        })
        .unwrap();
    runtime
}

fn message(page: &MountedPage, revision: u64, event_id: &str) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: page.connection.clone(),
        page: page.page.clone(),
        guard: None,
        csrf: page.csrf.clone(),
        revision,
        event_id: event_id.to_string(),
        kind: ClientKind::Event,
        target: "tree".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
    }
}

fn call(
    page: &MountedPage,
    revision: u64,
    event_id: &str,
    method: &str,
    params: Vec<Value>,
) -> ClientMessage {
    let mut message = message(page, revision, event_id);
    message.calls = vec![ComponentCall {
        method: method.to_string(),
        params,
        metadata: json!({}),
    }];
    message
}

fn update(
    page: &MountedPage,
    revision: u64,
    event_id: &str,
    path: &str,
    value: Value,
) -> ClientMessage {
    let mut message = message(page, revision, event_id);
    message.updates = vec![ComponentUpdate {
        path: path.to_string(),
        value,
    }];
    message
}

fn morph_html(message: &ServerMessage) -> &str {
    assert_eq!(message.error, None);
    message
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .expect("morph effect")
}

fn snapshot(html: &str) -> Value {
    let marker = "data-livecell-store data-livecell-key=\"lc-store\">";
    let start = html.find(marker).expect("store snapshot") + marker.len();
    let end = start + html[start..].find("</script>").expect("snapshot end");
    serde_json::from_str(&html[start..end]).expect("snapshot is JSON")
}

/// 某个节点 treeitem 开始标签里的全部属性文本。
fn item_tag<'a>(html: &'a str, id: &str) -> &'a str {
    let marker = format!("data-kxed-tree-id=\"{id}\"");
    let at = html
        .find(&marker)
        .unwrap_or_else(|| panic!("treeitem {id} missing\n{html}"));
    let start = html[..at].rfind("<li").expect("treeitem start");
    let end = at + html[at..].find('>').expect("treeitem end");
    &html[start..end]
}

#[tokio::test]
async fn expanding_a_lazy_node_loads_its_children_in_the_event() {
    let calls = Calls::default();
    let runtime = runtime(calls.clone());
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/files", None, viewer.clone()).await.unwrap();
    assert!(item_tag(mounted.html.__rendered(), "src").contains("aria-expanded=\"false\""));
    assert!(!mounted.html.__rendered().contains("main.rs"));

    let expanded = runtime
        .handle(
            call(
                &mounted,
                mounted.revision,
                "e1",
                "$tree.files.$toggle",
                vec![json!("src")],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&expanded);
    assert!(
        item_tag(html, "src").contains("aria-expanded=\"true\""),
        "{html}"
    );
    assert!(
        item_tag(html, "main").contains("aria-level=\"2\""),
        "{html}"
    );
    assert!(
        item_tag(html, "lib").contains("aria-posinset=\"2\""),
        "{html}"
    );
    assert_eq!(snapshot(html)["$tree"]["files"]["expanded"], json!(["src"]));
    assert_eq!(*calls.lock().unwrap(), ["src"]);

    let collapsed = runtime
        .handle(
            call(
                &mounted,
                expanded.revision,
                "e2",
                "$tree.files.$toggle",
                vec![json!("src")],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&collapsed);
    assert!(!html.contains("main.rs"), "折叠后子树不再渲染\n{html}");
    let again = runtime
        .handle(
            call(
                &mounted,
                collapsed.revision,
                "e3",
                "$tree.files.$toggle",
                vec![json!("src")],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&again).contains("main.rs"));
    assert_eq!(calls.lock().unwrap().len(), 1, "已取回的子节点不再重复取数");
}

#[tokio::test]
async fn a_failed_load_renders_an_alert_and_keeps_the_node_collapsed() {
    let runtime = runtime(Calls::default());
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/files", None, viewer.clone()).await.unwrap();
    let response = runtime
        .handle(
            call(
                &mounted,
                mounted.revision,
                "f1",
                "$tree.files.$expand",
                vec![json!("broken")],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&response);
    assert!(
        item_tag(html, "broken").contains("aria-expanded=\"false\""),
        "{html}"
    );
    let alert = html
        .find("role=\"alert\"")
        .expect("load error is announced");
    assert!(
        html[alert..].contains(">Folder is unavailable</p>"),
        "{html}"
    );
}
