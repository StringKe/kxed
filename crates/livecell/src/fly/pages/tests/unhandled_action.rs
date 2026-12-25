//! P0 消灭假成功：未绑定 procedure 且未覆写 `PageContract::run_action` 的动作不得发出成功提示。

use super::admin_panel;
use crate::fly::pages::{PageBody, PageContract};
use crate::fly::{ResourceAction, ResourceError};
use crate::sdui::{Effect, EventCtx, LivecellRuntime, PageLanguage, Viewer};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct UnhandledActionPage;

impl PageContract for UnhandledActionPage {
    fn route() -> &'static str {
        "unhandled-action"
    }

    fn localized_label(_page: &impl PageLanguage) -> String {
        "未接处理器测试页".to_owned()
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::page("save")
                .configure(|a| a.label("保存"))
                .success_notification("已保存"),
        ]
    }

    fn render(&self, _body: &mut PageBody<'_>) {}
}

struct HandledActionPage {
    runs: Arc<AtomicUsize>,
}

impl PageContract for HandledActionPage {
    fn route() -> &'static str {
        "handled-action"
    }

    fn localized_label(_page: &impl PageLanguage) -> String {
        "已接处理器测试页".to_owned()
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::page("save")
                .configure(|a| a.label("保存"))
                .success_notification("已保存"),
        ]
    }

    async fn run_action(
        &mut self,
        action: &str,
        _data: &Value,
        _ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        if action == "save" {
            self.runs.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    fn render(&self, _body: &mut PageBody<'_>) {}
}

#[tokio::test]
async fn page_contract_unhandled_action_returns_error_instead_of_fake_success() {
    let runtime = LivecellRuntime::default();
    let runs = Arc::new(AtomicUsize::new(0));
    let runs_clone = runs.clone();
    admin_panel()
        .fly_page(|| UnhandledActionPage)
        .fly_page(move || HandledActionPage {
            runs: runs_clone.clone(),
        })
        .register(&runtime)
        .unwrap();

    let notifications = |effects: &[Effect]| -> String {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::Morph { target, html } if target == "livecell-notifications" => {
                    Some(crate::fly::strip_kx_anchors(html))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    // 未覆写 run_action 且未绑定 procedure：必须报错通知，绝不出现「已保存」成功提示。
    let mut unhandled = runtime
        .test("/admin/unhandled-action", Viewer::authenticated("op"))
        .await
        .unwrap();
    let outcome = unhandled.call("$resource.action.save", []).await.unwrap();
    let unhandled_notifs = notifications(&outcome.effects);
    assert!(
        !unhandled_notifs.contains("data-level=\"success\"")
            && !unhandled_notifs.contains("已保存"),
        "unhandled page action must not emit fake success: {unhandled_notifs}"
    );
    assert!(
        unhandled_notifs.contains("data-level=\"danger\""),
        "unhandled page action must emit danger notification: {unhandled_notifs}"
    );

    // 显式覆写 run_action：真实执行并收到「已保存」。
    let mut handled = runtime
        .test("/admin/handled-action", Viewer::authenticated("op"))
        .await
        .unwrap();
    let ok = handled.call("$resource.action.save", []).await.unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    let ok_notifs = notifications(&ok.effects);
    assert!(
        ok_notifs.contains("data-level=\"success\"") && ok_notifs.contains("已保存"),
        "{ok_notifs}"
    );
}
