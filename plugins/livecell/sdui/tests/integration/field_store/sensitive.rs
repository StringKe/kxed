use super::support::*;
use kxed_livecell_sdui::*;
use kxed_livecell_sdui::{
    ComponentFuture, EventContext, Html, Repeater, Schema, Step, TextInput, Wizard,
};
use serde_json::json;

/// Repeater 的 item 作用域把敏感字段限定成 `members.0.password`，快照剔除必须能穿数组。
struct TeamPage;

impl LiveComponent for TeamPage {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move { Err(LiveError::not_found(format!("unexpected {}", event.target))) })
    }

    fn render(&self, context: kxed_livecell_sdui::RenderContext<'_>) -> Html {
        context.render(
            Repeater::make("members").schema(
                Schema::new()
                    .component(TextInput::make("name").live())
                    .component(TextInput::make("password").password().live()),
            ),
        )
    }
}

/// Wizard 只渲染活动 step，上一步的敏感字段这一次根本不进渲染树。
struct FlowPage;

impl LiveComponent for FlowPage {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move { Err(LiveError::not_found(format!("unexpected {}", event.target))) })
    }

    fn render(&self, context: kxed_livecell_sdui::RenderContext<'_>) -> Html {
        context.render(
            Wizard::make("flow").steps([
                Step::make("Credentials")
                    .schema(Schema::new().component(TextInput::make("password").password().live())),
                Step::make("Profile")
                    .schema(Schema::new().component(TextInput::make("nickname").live())),
            ]),
        )
    }
}

fn snapshot(html: &str) -> &str {
    let script = html
        .split_once("data-livecell-key=\"lc-store\">")
        .expect("store snapshot")
        .1;
    script
        .split_once("</script>")
        .expect("store snapshot end")
        .0
}

#[tokio::test]
async fn array_scoped_sensitive_fields_are_stripped_from_the_store_snapshot() {
    let runtime = LivecellRuntime::default();
    runtime.recovery(true);
    runtime.page("/team", || TeamPage).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/team", None, viewer.clone()).await.unwrap();
    let named = runtime
        .handle(
            patch(&mounted, 0, "n0", "field:members.0.name", json!("alice")),
            &viewer,
        )
        .await
        .unwrap();
    let secret = runtime
        .handle(
            patch(
                &mounted,
                named.revision,
                "p0",
                "field:members.0.password",
                json!("hunter2"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&secret);
    let snapshot = snapshot(html);
    assert!(!snapshot.contains("hunter2"), "{snapshot}");
    assert!(snapshot.contains("\"name\":\"alice\""), "{snapshot}");
}

#[tokio::test]
async fn sensitive_fields_stay_stripped_after_the_wizard_leaves_their_step() {
    let runtime = LivecellRuntime::default();
    runtime.recovery(true);
    runtime.page("/flow", || FlowPage).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/flow", None, viewer.clone()).await.unwrap();
    let secret = runtime
        .handle(
            patch(&mounted, 0, "p0", "field:password", json!("hunter2")),
            &viewer,
        )
        .await
        .unwrap();
    assert!(!snapshot(morph_html(&secret)).contains("hunter2"));

    let stepped = runtime
        .handle(
            follow(
                &mounted,
                &secret,
                "next",
                kxed_livecell_sdui::FIELD_NEXT,
                vec![json!("flow")],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&stepped);
    assert!(html.contains("name=\"nickname\""), "{html}");
    // 第 2 步不渲染 password，本次渲染收集不到它的标记，累积集合是唯一防线。
    assert!(!snapshot(html).contains("hunter2"), "{html}");
}

#[tokio::test]
async fn an_over_limit_field_path_is_rejected_and_the_page_survives() {
    let runtime = LivecellRuntime::default();
    runtime.page("/owned", || OwnedFields).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/owned", None, viewer.clone()).await.unwrap();
    let started = std::time::Instant::now();
    let rejected = runtime
        .handle(
            patch(
                &mounted,
                0,
                "oom",
                "field:members.100000000.email",
                json!("x"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    // 按下标扩容 1 亿个元素要数 GB 与数秒，路径判定是微秒级。
    const NO_ALLOCATION_BOUND: std::time::Duration = std::time::Duration::from_secs(5);
    assert!(started.elapsed() < NO_ALLOCATION_BOUND);
    let error = rejected.error.as_ref().expect("resource limit error");
    assert_eq!(error.code, "resource_limit");
    assert_eq!(rejected.revision, 1);

    // page 仍存活并继续处理下一条命令，且被拒的路径没有留下任何 store 痕迹。
    let accepted = runtime
        .handle(
            patch(
                &mounted,
                rejected.revision,
                "ok",
                "field:members.0.email",
                json!("a@b.c"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&accepted);
    assert!(html.contains("value=\"a@b.c\""), "{html}");
}
