//! 树与 TreeSelect 在真实 `LivecellRuntime` 上的往返合同：懒加载经事件取数、勾选联动写回 store、伪造的 store 写入被过滤成树里存在的 id，以及换进程重挂后展开状态从快照读回。

use kxed_livecell::sdui::*;
use serde_json::{Value, json};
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
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.tree.handle(&event, ctx).await;
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        ctx.render(Tree::make(&self.tree).label("Files"))
    }
}

struct CategoryPage {
    tree: TreeState,
}

impl LiveComponent for CategoryPage {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let select = TreeSelect::make("category", &self.tree);
        select.handle(&mut self.tree, &event, ctx).await;
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        ctx.render(TreeSelect::make("category", &self.tree).label("Category"))
    }
}

fn runtime(calls: Calls) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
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

/// 最近一条命令须成功，再取当前整页。
fn page_html<'a>(page: &'a LiveTest<'_>) -> &'a str {
    assert_eq!(page.response().expect("a command was sent").error, None);
    page.html()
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
    let mut page = runtime.test("/files", Viewer::anonymous()).await.unwrap();
    assert!(item_tag(page.html(), "src").contains("aria-expanded=\"false\""));
    page.assert_dont_see("main.rs");

    page.call("$tree.files.$toggle", [json!("src")])
        .await
        .unwrap();
    let html = page_html(&page);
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

    page.call("$tree.files.$toggle", [json!("src")])
        .await
        .unwrap();
    let html = page_html(&page);
    assert!(!html.contains("main.rs"), "折叠后子树不再渲染\n{html}");
    page.call("$tree.files.$toggle", [json!("src")])
        .await
        .unwrap();
    assert!(page_html(&page).contains("main.rs"));
    assert_eq!(calls.lock().unwrap().len(), 1, "已取回的子节点不再重复取数");
}

#[tokio::test]
async fn a_failed_load_renders_an_alert_and_keeps_the_node_collapsed() {
    let runtime = runtime(Calls::default());
    let mut page = runtime.test("/files", Viewer::anonymous()).await.unwrap();
    page.call("$tree.files.$expand", [json!("broken")])
        .await
        .unwrap();
    let html = page_html(&page);
    assert!(
        item_tag(html, "broken").contains("aria-expanded=\"false\""),
        "{html}"
    );
    let alert = html
        .find("role=\"alert\"")
        .expect("load error is announced");
    assert!(
        html[alert..].contains("><!--kx:t-->Folder is unavailable<!--/kx:t--></p>"),
        "{html}"
    );
}
