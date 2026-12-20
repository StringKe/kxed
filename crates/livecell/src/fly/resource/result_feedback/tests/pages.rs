use super::*;
use crate::sdui::Effect;

fn has_toast(reply: &crate::ServerMessage, needle: &str) -> bool {
    reply.effects.iter().any(|effect| match effect {
        Effect::Morph { target, html } if target == "livecell-notifications" => {
            html.contains(needle)
        }
        _ => false,
    })
}

#[tokio::test]
async fn create_mount_form_warning_shows_survives_typing_and_dismisses() {
    let channels = ChannelsResource::new();
    channels.set_mount_warning(Some("归因服务暂不可用，请稍后刷新"));
    let runtime = panel_runtime_for(channels.clone());
    let alice = operator("alice", "sess-create-warn");

    let mut page = runtime
        .test("/admin/channels/create", alice.clone())
        .await
        .expect("mount create");
    page.assert_see("kxed-resource-feedback")
        .assert_see("归因服务暂不可用，请稍后刷新")
        .assert_see(ACTION_DISMISS_FEEDBACK);

    // 表单输入变更不冲掉 mount_form 的服务不可用提示。
    page.set("field:name", "Organic")
        .sync()
        .await
        .expect("sync field");
    page.assert_see("归因服务暂不可用，请稍后刷新");

    // 点击关闭后服务端同步移除。
    page.call(ACTION_DISMISS_FEEDBACK, [])
        .await
        .expect("dismiss feedback");
    page.assert_dont_see("归因服务暂不可用，请稍后刷新");
    assert!(channels.feedback.is_empty());
}

#[tokio::test]
async fn create_feedback_survives_navigation_to_list_and_isolates_sessions() {
    let channels = ChannelsResource::new();
    let runtime = panel_runtime_for(channels.clone());
    let alice = operator("alice", "sess-alice-1");
    let alice_other = operator("alice", "sess-alice-2");
    let bob = operator("bob", "sess-bob-1");

    let mut page = runtime
        .test("/admin/channels/create", alice.clone())
        .await
        .expect("mount create");
    let reply = page
        .set("field:name", "FB-01")
        .submit(ACTION_SAVE)
        .await
        .expect("submit create");

    // 跳转到列表页后持久展示自定义 warning，且不弹冲突的通用「已创建」toast。
    assert!(
        !has_toast(reply, "data-notification-id="),
        "custom page feedback should suppress generic created toast"
    );
    page.assert_see("kxed-resource-feedback")
        .assert_see("渠道已创建，但部分专属账号尚未就绪 #2");

    // 其他会话、其他用户与再次打开列表都不会看到该条提示。
    runtime
        .test("/admin/channels", alice_other)
        .await
        .unwrap()
        .assert_dont_see("渠道已创建，但部分专属账号尚未就绪 #2");
    runtime
        .test("/admin/channels", bob)
        .await
        .unwrap()
        .assert_dont_see("渠道已创建，但部分专属账号尚未就绪 #2");
    runtime
        .test("/admin/channels", alice.clone())
        .await
        .unwrap()
        .assert_dont_see("渠道已创建，但部分专属账号尚未就绪 #2");

    // 在当前列表页执行无页面级提示的动作（unpublish）后，旧提示自动清除且正常弹该动作的 toast。
    let unpublish = ChannelsResource::actions()[1].method();
    let unpublish_reply = page
        .call(&unpublish, [json!("2")])
        .await
        .expect("unpublish");
    assert!(has_toast(unpublish_reply, "已下架"));
    page.assert_dont_see("渠道已创建，但部分专属账号尚未就绪 #2");
    assert!(channels.feedback.is_empty());
}

#[tokio::test]
async fn after_create_edit_keeps_create_feedback_and_mount_form_warning_together() {
    let channels = ChannelsResource::new();
    let runtime = runtime_for(&channels, AfterCreate::Edit);
    let alice = operator("alice", "sess-after-edit");

    let mut page = runtime
        .test("/channels/create", alice.clone())
        .await
        .expect("mount create");
    channels.set_mount_warning(Some("归因服务暂不可用，请稍后刷新"));
    page.set("field:name", "Search-01")
        .submit(ACTION_SAVE)
        .await
        .expect("create to edit");

    // 跳转到编辑页后，create() 的提示与 EditPage mount_form 的 warning 并存，互不覆盖。
    page.assert_see("渠道已创建，但部分专属账号尚未就绪 #2")
        .assert_see("归因服务暂不可用，请稍后刷新");

    // 编辑页保存时，update() 提示替换旧提示，且 refresh_form 的 mount_form warning 也保留。
    let save_reply = page
        .set("field:name", "Search-02")
        .submit(ACTION_SAVE)
        .await
        .expect("save edit");
    assert!(
        !has_toast(save_reply, "data-notification-id="),
        "custom update feedback should suppress generic saved toast"
    );
    page.assert_dont_see("渠道已创建，但部分专属账号尚未就绪 #2")
        .assert_see("已保存草稿，尚未发布，用户端不会更新")
        .assert_see("归因服务暂不可用，请稍后刷新");

    // 下一次保存失败时，清掉旧的成功草稿提示，仅保留提交区服务错误。
    channels.fail_update.store(true, AtomicOrdering::Relaxed);
    page.set("field:name", "Search-03")
        .submit(ACTION_SAVE)
        .await
        .expect("failed save");
    page.assert_dont_see("已保存草稿，尚未发布，用户端不会更新")
        .assert_see("Upstream write failed");
}

#[tokio::test]
async fn view_page_and_embedded_relation_isolate_feedback_and_dismiss_cleanly() {
    let channels = ChannelsResource::new();
    let runtime = runtime_for(&channels, AfterCreate::Index);
    let alice = operator("alice", "sess-view-rel");

    let mut view = runtime
        .test("/channels/1", alice.clone())
        .await
        .expect("mount view");

    // 父详情页动作成功后，即使随后的 find() 遇到可重试错误，新反馈仍留在详情页上。
    channels.fail_read.store(true, AtomicOrdering::Relaxed);
    let provision = ChannelsResource::actions()[0].method();
    view.call(&provision, [json!("1")])
        .await
        .expect("provision parent");
    view.assert_see("专属账号补齐完成 #1");

    // 内嵌关联子表动作在同一详情页上展示自己的反馈，且与父页反馈互不覆盖。
    view.call("fly_action:accounts:sync_attr", [])
        .await
        .expect("sync embedded relation");
    view.assert_see("专属账号补齐完成 #1")
        .assert_see("子表同步完成，1 条账号待人工补充")
        .assert_see("fly_dismiss_feedback:accounts");

    // 关闭内嵌子表提示只清子表提示，保留父详情页提示。
    view.call("fly_dismiss_feedback:accounts", [])
        .await
        .expect("dismiss embedded feedback");
    view.assert_dont_see("子表同步完成，1 条账号待人工补充")
        .assert_see("专属账号补齐完成 #1");

    // 关闭父详情页提示。
    view.call(ACTION_DISMISS_FEEDBACK, [])
        .await
        .expect("dismiss parent feedback");
    view.assert_dont_see("专属账号补齐完成 #1");
}

#[tokio::test]
async fn two_tabs_in_one_login_only_see_the_feedback_they_submitted() {
    let mut channels = ChannelsResource::new();
    channels.submitted = Some(Arc::new(tokio::sync::Barrier::new(2)));
    let runtime = runtime_for(&channels, AfterCreate::Index);
    let viewer = operator("alice", "shared-login");

    let mut create = runtime
        .test("/channels/create", viewer.clone())
        .await
        .unwrap();
    let mut view = runtime.test("/channels/1", viewer.clone()).await.unwrap();
    let provision = ChannelsResource::actions()[0].method();
    create.set("field:name", "Concurrent");

    let (created, provisioned) = tokio::join!(
        create.submit(ACTION_SAVE),
        view.call(&provision, [json!("1")])
    );
    created.unwrap();
    provisioned.unwrap();

    create
        .assert_see("渠道已创建，但部分专属账号尚未就绪 #2")
        .assert_dont_see("专属账号补齐完成 #1");
    view.assert_see("专属账号补齐完成 #1")
        .assert_dont_see("渠道已创建，但部分专属账号尚未就绪 #2");
    assert!(channels.feedback.is_empty());
}

#[tokio::test]
async fn full_reload_after_create_requires_the_same_login_and_result() {
    struct FullReload;

    impl crate::NavigationAuthorizer for FullReload {
        async fn authorize(
            &self,
            request: crate::NavigationAuthorizeRequest<'_>,
        ) -> crate::NavigationDecision {
            match request.reason {
                crate::AuthorizeReason::Navigate => crate::NavigationDecision::Reload,
                _ => crate::NavigationDecision::Allow,
            }
        }
    }

    let channels = ChannelsResource::new();
    let runtime = runtime_for(&channels, AfterCreate::Index);
    runtime.set_navigation_authorizer(FullReload);
    let viewer = operator("alice", "session-1");

    let mut create = runtime
        .test("/channels/create", viewer.clone())
        .await
        .unwrap();
    let response = create
        .set("field:name", "Reloaded")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    let redirect = response
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Redirect { url } => Some(url),
            _ => None,
        })
        .expect("redirect after create");
    assert!(redirect.starts_with("/channels?_kxed_result="));

    runtime
        .test("/channels", viewer.clone())
        .await
        .unwrap()
        .assert_dont_see("渠道已创建，但部分专属账号尚未就绪 #2");
    runtime
        .test(redirect, operator("alice", "session-2"))
        .await
        .unwrap()
        .assert_dont_see("渠道已创建，但部分专属账号尚未就绪 #2");
    runtime
        .test(redirect, viewer.clone())
        .await
        .unwrap()
        .assert_see("渠道已创建，但部分专属账号尚未就绪 #2");
    runtime
        .test(redirect, viewer)
        .await
        .unwrap()
        .assert_dont_see("渠道已创建，但部分专属账号尚未就绪 #2");
    assert!(channels.feedback.is_empty());
}

#[tokio::test]
async fn anonymous_runtime_flows_support_mount_form_and_create_navigation_feedback() {
    let channels = ChannelsResource::new();
    channels.set_mount_warning(Some("服务暂不可用"));
    let runtime = runtime_for(&channels, AfterCreate::Index);

    let mut page = runtime
        .test("/channels/create", Viewer::anonymous())
        .await
        .unwrap();
    page.assert_see("服务暂不可用");

    page.set("field:name", "Anon")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    page.assert_see("渠道已创建，但部分专属账号尚未就绪 #2")
        .assert_dont_see("服务暂不可用");
    assert!(channels.feedback.is_empty());
}
