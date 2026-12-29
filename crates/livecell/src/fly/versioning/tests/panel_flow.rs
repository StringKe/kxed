//! `VersionHistoryPanel` 完整 Livecell 渲染与服务端事件交互集成测试：覆盖预览与横幅、A/B 对比与交换、仅看差异与 Unified/Split 切换、分页加载、回滚二次确认与乐观锁冲突、权限裁剪与中途撤权拦截、Page/Drawer 模式。

use super::super::{
    ACTION_VERSION_CANCEL_ROLLBACK, ACTION_VERSION_COMPARE_CURRENT,
    ACTION_VERSION_CONFIRM_ROLLBACK, ACTION_VERSION_LOAD_MORE, ACTION_VERSION_OPEN_ROLLBACK,
    ACTION_VERSION_PREVIEW, ACTION_VERSION_PUBLISH, ACTION_VERSION_REFRESH,
    ACTION_VERSION_RETURN_CURRENT, ACTION_VERSION_SELECT_COMPARE, ACTION_VERSION_SET_DIFF_MODE,
    ACTION_VERSION_SWAP_COMPARE, ACTION_VERSION_TOGGLE_ONLY_CHANGES, InMemoryVersionHistory,
    InMemoryVersionRecord, VersionActionPermission, VersionActor, VersionHistoryPanel, VersionId,
    VersionStatus,
};
use crate::sdui::{LivecellRuntime, Locale, Viewer};
use serde_json::{Map, json};
use std::sync::Arc;

fn seeded_history() -> Arc<InMemoryVersionHistory> {
    let history = Arc::new(InMemoryVersionHistory::new());
    history.set_field_label("rate_limit", "限流阈值");
    history.set_field_label("webhook_secret", "回调密钥");

    let mut f1 = Map::new();
    f1.insert("rate_limit".to_owned(), json!(100));
    f1.insert("mode".to_owned(), json!("strict"));
    f1.insert("webhook_secret".to_owned(), json!("secret-v1"));
    history.push_version(
        "policy-1",
        InMemoryVersionRecord::new("v1", 1, VersionStatus::Published, "初始规则")
            .with_author(VersionActor::new("u1", "Alice"))
            .with_created_at("2026-12-19T08:00:00Z")
            .with_fields(f1)
            .with_redacted(["webhook_secret"])
            .with_raw_text("rate_limit = 100\nmode = \"strict\"", "toml"),
    );

    let mut f2 = Map::new();
    f2.insert("rate_limit".to_owned(), json!(250));
    f2.insert("mode".to_owned(), json!("strict"));
    f2.insert("burst".to_owned(), json!(50));
    f2.insert("webhook_secret".to_owned(), json!("secret-v2"));
    history.push_version(
        "policy-1",
        InMemoryVersionRecord::new("v2", 2, VersionStatus::Draft, "草稿扩容")
            .with_author(VersionActor::new("u2", "Bob"))
            .with_created_at("2026-12-20T09:00:00Z")
            .with_fields(f2)
            .with_redacted(["webhook_secret"])
            .with_raw_text("rate_limit = 250\nmode = \"strict\"\nburst = 50", "toml"),
    );

    let mut f3 = Map::new();
    f3.insert("rate_limit".to_owned(), json!(500));
    f3.insert("mode".to_owned(), json!("relaxed"));
    f3.insert("webhook_secret".to_owned(), json!("secret-v3"));
    history.push_version(
        "policy-1",
        InMemoryVersionRecord::new("v3", 3, VersionStatus::Current, "大促放量")
            .with_author(VersionActor::new("u1", "Alice"))
            .with_created_at("2026-12-21T10:00:00Z")
            .with_tags(["release", "hotfix"])
            .with_fields(f3)
            .with_redacted(["webhook_secret"])
            .with_raw_text("rate_limit = 500\nmode = \"relaxed\"", "toml"),
    );
    history
}

fn localized_runtime() -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    let catalog = crate::fly::i18n::catalog_builder().unwrap().build();
    runtime
        .i18n(
            catalog,
            Locale::en(),
            vec![
                Locale::en(),
                Locale::parse("zh-CN").unwrap(),
                Locale::parse("hi").unwrap(),
            ],
        )
        .unwrap();
    runtime
}

#[tokio::test]
async fn preview_compare_swap_diff_modes_and_pagination_work_end_to_end() {
    let history = seeded_history();
    let runtime = localized_runtime();
    let h = history.clone();
    runtime
        .page("/versions", move || {
            VersionHistoryPanel::new(h.clone(), "policy-1")
                .page_size(2)
                .page_mode()
                .resource_label("限流策略 #policy-1")
        })
        .unwrap();
    let zh = Locale::parse("zh-CN").unwrap();
    let mut page = runtime
        .test_localized("/versions", Viewer::authenticated("u1"), zh)
        .await
        .unwrap();

    let initial = page.html().to_owned();
    assert!(initial.contains("data-version-panel-mode=\"page\""));
    assert!(initial.contains("v3"));
    assert!(initial.contains("v2"));
    assert!(!initial.contains("data-version-id=\"v1\""));
    assert!(initial.contains("加载更多版本"));

    // 分页加载更多后出现 v1。
    page.call(ACTION_VERSION_LOAD_MORE, []).await.unwrap();
    assert!(page.html().contains("data-version-id=\"v1\""));

    // 点击预览历史版本 v1 -> 自动展示只读历史预览横幅与脱敏快照。
    page.call(ACTION_VERSION_PREVIEW, [json!("v1")])
        .await
        .unwrap();
    let preview_html = page.html().to_owned();
    assert!(preview_html.contains("data-version-banner=\"v1\""));
    assert!(preview_html.contains("data-snapshot-redacted=\"true\""));
    assert!(!preview_html.contains("secret-v1"));

    // 点击「返回当前版本」关闭历史预览横幅。
    page.call(ACTION_VERSION_RETURN_CURRENT, []).await.unwrap();
    assert!(!page.html().contains("data-version-banner=\"v1\""));

    // 双选 A/B 触发版本对比，并支持方向交换、仅看差异切换、Unified/Split 切换。
    page.call(ACTION_VERSION_SELECT_COMPARE, [json!("v1")])
        .await
        .unwrap();
    page.call(ACTION_VERSION_SELECT_COMPARE, [json!("v3")])
        .await
        .unwrap();
    let cmp_html = page.html().to_owned();
    assert!(cmp_html.contains("data-diff-mode=\"unified\""));
    assert!(cmp_html.contains("data-diff-redacted=\"true\""));
    assert!(cmp_html.contains("data-version-id=\"v1\""));
    assert!(cmp_html.contains("data-compare-role=\"base\""));
    assert!(cmp_html.contains("data-compare-role=\"target\""));
    assert!(!cmp_html.contains("secret-v1") && !cmp_html.contains("secret-v3"));

    // 交换方向：v1 -> v3 变为 v3 -> v1（表头顺序反转）。
    page.call(ACTION_VERSION_SWAP_COMPARE, []).await.unwrap();
    let swapped = page.html().to_owned();
    let v3_base_pos = swapped.find("data-version-id=\"v3\"").unwrap();
    let v3_slice = &swapped[v3_base_pos..v3_base_pos + 180];
    assert!(
        v3_slice.contains("data-compare-role=\"base\""),
        "v3 应成为基准 A: {v3_slice}"
    );

    // 下拉选择器直接切换 base 版本为 v2。
    page.set("field:$versioning.base", "v2");
    page.sync().await.unwrap();
    let changed_base = page.html().to_owned();
    let v2_pos = changed_base.find("data-version-id=\"v2\"").unwrap();
    let v2_slice = &changed_base[v2_pos..v2_pos + 180];
    assert!(
        v2_slice.contains("data-compare-role=\"base\""),
        "v2 应成为基准 A: {v2_slice}"
    );

    // 切换仅看差异与并排视图。
    page.call(ACTION_VERSION_TOGGLE_ONLY_CHANGES, [])
        .await
        .unwrap();
    assert!(page.html().contains("data-only-changes=\"true\""));

    page.call(ACTION_VERSION_SET_DIFF_MODE, [json!("split")])
        .await
        .unwrap();
    assert!(page.html().contains("data-diff-view=\"split\""));
}

#[tokio::test]
async fn rollback_requires_reason_confirms_and_detects_optimistic_lock_conflict() {
    let history = seeded_history();
    let runtime = localized_runtime();
    let h = history.clone();
    runtime
        .page("/rollback", move || {
            VersionHistoryPanel::new(h.clone(), "policy-1").require_rollback_reason()
        })
        .unwrap();
    let zh = Locale::parse("zh-CN").unwrap();
    let mut page = runtime
        .test_localized("/rollback", Viewer::authenticated("admin-1"), zh)
        .await
        .unwrap();

    // 打开回滚二次确认框并展示影响预览。
    page.call(ACTION_VERSION_OPEN_ROLLBACK, [json!("v1")])
        .await
        .unwrap();
    let dialog_html = page.html().to_owned();
    assert!(dialog_html.contains("data-rollback-dialog=\"true\""));
    assert!(dialog_html.contains("回滚到这个版本？"));
    assert!(dialog_html.contains("回滚影响预览"));
    // 用表单确认弹窗：对话框有名称，焦点与 Escape 由 kxedFormConfirm 管，取消键是它点的那一个。
    for part in [
        "x-data=\"kxedFormConfirm()\"",
        "role=\"dialog\"",
        "aria-labelledby=\"kxed-form-confirm-heading\"",
        "x-ref=\"formConfirmCancel\"",
        "确认回滚",
    ] {
        assert!(dialog_html.contains(part), "{part}: {dialog_html}");
    }

    // 未填原因提交被拦截。
    page.call(ACTION_VERSION_CONFIRM_ROLLBACK, [])
        .await
        .unwrap();
    assert!(page.html().contains("data-rollback-dialog=\"true\""));
    assert!(page.html().contains("需要填写变更原因后才能执行回滚"));

    // 模拟并发修改：后台悄悄写入新版本 v4，使乐观锁 expected_version=v3 失效。
    history.push_version(
        "policy-1",
        InMemoryVersionRecord::new("v4", 4, VersionStatus::Current, "并发发布"),
    );
    page.set("field:$versioning.rollback_reason", "回退错误配置");
    page.call(ACTION_VERSION_CONFIRM_ROLLBACK, [])
        .await
        .unwrap();
    let conflict_html = page.html().to_owned();
    assert!(conflict_html.contains("data-rollback-conflict=\"true\""));
    assert!(conflict_html.contains("当前版本已被更新"));
    assert!(conflict_html.contains("刷新版本列表"));
    assert_eq!(
        history.current_version("policy-1"),
        Some(VersionId::new("v4"))
    );

    // 刷新列表后重新发起回滚并成功落库，产生 v5。
    page.call(ACTION_VERSION_REFRESH, []).await.unwrap();
    assert!(!page.html().contains("data-rollback-dialog=\"true\""));
    page.call(ACTION_VERSION_OPEN_ROLLBACK, [json!("v1")])
        .await
        .unwrap();
    page.set("field:$versioning.rollback_reason", "核对后确认回滚");
    page.call(ACTION_VERSION_CONFIRM_ROLLBACK, [])
        .await
        .unwrap();
    assert!(!page.html().contains("data-rollback-dialog=\"true\""));
    assert_eq!(
        history.current_version("policy-1"),
        Some(VersionId::new("v5"))
    );

    // 取消回滚确认框与发布草稿版本测试。
    page.call(ACTION_VERSION_OPEN_ROLLBACK, [json!("v2")])
        .await
        .unwrap();
    assert!(page.html().contains("data-rollback-dialog=\"true\""));
    page.call(ACTION_VERSION_CANCEL_ROLLBACK, []).await.unwrap();
    assert!(!page.html().contains("data-rollback-dialog=\"true\""));

    page.call(ACTION_VERSION_PUBLISH, [json!("v2")])
        .await
        .unwrap();
    assert_eq!(
        history.current_version("policy-1"),
        Some(VersionId::new("v2"))
    );
}

#[tokio::test]
async fn permissions_prune_buttons_and_enforce_server_side_revocation() {
    let history = seeded_history();
    history.set_permissions(VersionActionPermission::read_only());
    let runtime = LivecellRuntime::default();
    let h = history.clone();
    runtime
        .page("/drawer", move || {
            VersionHistoryPanel::new(h.clone(), "policy-1").in_drawer("policy-versions")
        })
        .unwrap();
    let mut page = runtime
        .test("/drawer", Viewer::authenticated("auditor"))
        .await
        .unwrap();

    // Drawer 模式渲染，且只读权限下不输出回滚与发布按钮。
    let html = page.html().to_owned();
    assert!(html.contains("kxed-drawer"));
    assert!(!html.contains(ACTION_VERSION_OPEN_ROLLBACK));
    assert!(!html.contains(ACTION_VERSION_PUBLISH));

    // 即使客户端强行发送回滚事件，服务端二次校验也必须拒绝。
    page.call(ACTION_VERSION_OPEN_ROLLBACK, [json!("v1")])
        .await
        .unwrap();
    assert!(!page.html().contains("data-rollback-dialog=\"true\""));

    // 中途彻底收回 compare 权限后，对比请求也会被服务端拒绝。
    history.set_permissions(VersionActionPermission::read_only().with_compare(false));
    page.call(ACTION_VERSION_COMPARE_CURRENT, [json!("v1")])
        .await
        .unwrap();
    assert!(!page.html().contains("kxed-version-compare-bar"));
}

#[tokio::test]
async fn revoking_view_permission_clears_cached_sensitive_views_across_read_actions() {
    for action in [
        (ACTION_VERSION_PREVIEW, vec![json!("v1")]),
        (ACTION_VERSION_COMPARE_CURRENT, vec![json!("v1")]),
        (ACTION_VERSION_LOAD_MORE, vec![]),
    ] {
        let history = seeded_history();
        let runtime = LivecellRuntime::default();
        let h = history.clone();
        runtime
            .page("/versions", move || {
                VersionHistoryPanel::new(h.clone(), "policy-1").page_size(2)
            })
            .unwrap();
        let mut page = runtime
            .test("/versions", Viewer::authenticated("admin"))
            .await
            .unwrap();

        // 先加载预览与回滚确认弹窗，确保内存里缓存了列表、预览快照与回滚态。
        page.call(ACTION_VERSION_PREVIEW, [json!("v2")])
            .await
            .unwrap();
        page.call(ACTION_VERSION_OPEN_ROLLBACK, [json!("v2")])
            .await
            .unwrap();
        assert!(page.html().contains("data-version-banner=\"v2\""));
        assert!(page.html().contains("data-rollback-dialog=\"true\""));
        assert!(page.html().contains("data-version-id=\"v3\""));

        // 中途彻底收回查看权限后再触发只读操作，已缓存的敏感视图必须同步清空。
        history.set_permissions(VersionActionPermission::none());
        page.call(action.0, action.1).await.unwrap();
        let after = page.html();
        assert!(
            !after.contains("data-version-banner="),
            "{}: preview snapshot leaked: {after}",
            action.0
        );
        assert!(
            !after.contains("data-rollback-dialog=\"true\""),
            "{}: rollback confirm leaked: {after}",
            action.0
        );
        assert!(
            !after.contains("data-version-id=\"v3\""),
            "{}: cached versions leaked: {after}",
            action.0
        );
        assert!(
            !after.contains("kxed-version-compare-bar"),
            "{}: compare diff leaked: {after}",
            action.0
        );
    }
}
