use super::*;

#[tokio::test]
async fn create_page_secret_reveals_once_on_list_and_hides_from_other_sessions_and_reload() {
    let keys = ApiKeysResource::new();
    let runtime = runtime_for(&keys, AfterCreate::Index);
    let alice = operator("alice", "sess-alice-1");
    let alice_other_session = operator("alice", "sess-alice-2");
    let readonly_viewer = Viewer::authenticated("readonly")
        .with_guard("admin")
        .with_tenant("acme")
        .with_auth_session("sess-ro");

    let mut create_page = runtime
        .test("/keys/create", alice.clone())
        .await
        .expect("mount create");
    create_page
        .set("field:name", "Webhook")
        .submit(ACTION_SAVE)
        .await
        .expect("save key");

    create_page
        .assert_see("kxed-secret-reveal")
        .assert_see("kx_created_secret_2")
        .assert_see("data-livecell-copy=\"kx_created_secret_2\"");

    create_page
        .call(ACTION_DISMISS_SECRET, [])
        .await
        .expect("dismiss secret");
    create_page.assert_dont_see("kx_created_secret_2");

    let reloaded = runtime
        .test("/keys", alice.clone())
        .await
        .expect("reload alice list");
    reloaded.assert_dont_see("kx_created_secret_2");

    keys.secrets.put(
        &alice,
        OneTimeSecret::new("kx_pending_secret_3").label("API Key"),
    );
    let other_list = runtime
        .test("/keys", alice_other_session)
        .await
        .expect("mount other session");
    other_list.assert_dont_see("kx_pending_secret_3");

    let ro_list = runtime
        .test("/keys", readonly_viewer)
        .await
        .expect("mount readonly");
    ro_list.assert_dont_see("kx_pending_secret_3");

    let alice_list = runtime
        .test("/keys", alice)
        .await
        .expect("mount alice list");
    alice_list
        .assert_see("kxed-secret-reveal")
        .assert_see("kx_pending_secret_3");
}

#[tokio::test]
async fn create_page_secret_reveals_once_on_the_detail_page() {
    let keys = ApiKeysResource::new();
    let runtime = runtime_for(&keys, AfterCreate::View);
    let alice = operator("alice", "sess-alice-detail");
    let mut page = runtime
        .test("/keys/create", alice.clone())
        .await
        .expect("mount create");
    page.set("field:name", "Webhook")
        .submit(ACTION_SAVE)
        .await
        .expect("save key");
    page.assert_see("kx_created_secret_2")
        .assert_see("Webhook")
        .assert_dont_see("Primary");
    runtime
        .test("/keys/2", alice)
        .await
        .expect("reload detail")
        .assert_dont_see("kx_created_secret_2");
}

#[tokio::test]
async fn custom_action_secret_reveals_on_view_page_and_never_leaks_to_edit_schema_state() {
    let keys = ApiKeysResource::new();
    let runtime = runtime_for(&keys, AfterCreate::Edit);
    let alice = operator("alice", "sess-alice-view");

    let mut view_page = runtime
        .test("/keys/1", alice.clone())
        .await
        .expect("mount view");
    view_page.assert_dont_see("kx_rotated_secret_1");

    let rotate_method = ApiKeysResource::actions()[0].method();
    view_page
        .call(&rotate_method, [json!("1")])
        .await
        .expect("rotate action");
    view_page
        .assert_see("kxed-secret-reveal")
        .assert_see("kx_rotated_secret_1")
        .assert_see("data-livecell-copy=\"kx_rotated_secret_1\"");

    let reloaded_view = runtime
        .test("/keys/1", alice.clone())
        .await
        .expect("reload view");
    reloaded_view.assert_dont_see("kx_rotated_secret_1");

    let mut create_page = runtime
        .test("/keys/create", alice.clone())
        .await
        .expect("mount create");
    create_page
        .set("field:name", "Signing")
        .submit(ACTION_SAVE)
        .await
        .expect("create key");

    create_page
        .assert_see("kxed-secret-reveal")
        .assert_see("kx_created_secret_2")
        .assert_see("data-livecell-copy=\"kx_created_secret_2\"");
    assert!(
        !create_page.html().contains("value=\"kx_created_secret_2\""),
        "secret must not be bound into form field values"
    );

    let reloaded_edit = runtime
        .test("/keys/2/edit", alice)
        .await
        .expect("reload edit");
    reloaded_edit.assert_dont_see("kx_created_secret_2");
}

#[tokio::test]
async fn a_retryable_reload_keeps_the_fresh_secret_instead_of_the_old_one() {
    let keys = ApiKeysResource::new();
    let runtime = runtime_for(&keys, AfterCreate::Index);
    let viewer = operator("alice", "session");
    keys.secrets
        .put(&viewer, OneTimeSecret::new("kx_old_value"));
    let mut page = runtime.test("/keys/1", viewer).await.unwrap();
    page.assert_see("kx_old_value");
    keys.fail_read
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let method = ApiKeysResource::actions()[0].method();
    page.call(&method, [json!("1")]).await.unwrap();
    page.assert_dont_see("kx_old_value")
        .assert_see("kx_rotated_secret_1");
    assert!(keys.secrets.is_empty());
}

#[tokio::test]
async fn two_tabs_in_one_login_reveal_only_the_result_they_submitted() {
    let mut keys = ApiKeysResource::new();
    keys.submitted = Some(Arc::new(tokio::sync::Barrier::new(2)));
    let runtime = runtime_for(&keys, AfterCreate::Index);
    let viewer = operator("alice", "session");
    let mut create = runtime.test("/keys/create", viewer.clone()).await.unwrap();
    let mut rotate = runtime.test("/keys/1", viewer.clone()).await.unwrap();
    let method = ApiKeysResource::actions()[0].method();
    create.set("field:name", "Second");
    let (created, rotated) = tokio::join!(
        create.submit(ACTION_SAVE),
        rotate.call(&method, [json!("1")])
    );
    created.unwrap();
    rotated.unwrap();
    create
        .assert_see("kx_created_secret_2")
        .assert_dont_see("kx_rotated_secret_1");
    rotate
        .assert_see("kx_rotated_secret_1")
        .assert_dont_see("kx_created_secret_2");
    assert!(keys.secrets.is_empty());
    runtime
        .test("/keys", viewer)
        .await
        .unwrap()
        .assert_dont_see("kxed-secret-reveal-value");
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

    let keys = ApiKeysResource::new();
    let runtime = runtime_for(&keys, AfterCreate::Index);
    runtime.set_navigation_authorizer(FullReload);
    let viewer = operator("alice", "session");
    let mut create = runtime.test("/keys/create", viewer.clone()).await.unwrap();
    let response = create
        .set("field:name", "New")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    let redirect = response
        .effects
        .iter()
        .find_map(|effect| match effect {
            crate::Effect::Redirect { url } => Some(url),
            _ => None,
        })
        .expect("redirect after create");
    assert!(redirect.starts_with("/keys?_kxed_result="));
    assert!(!redirect.contains("kx_created_secret"));
    runtime
        .test("/keys", viewer.clone())
        .await
        .unwrap()
        .assert_dont_see("kx_created_secret_2");
    runtime
        .test(redirect, operator("alice", "second"))
        .await
        .unwrap()
        .assert_dont_see("kx_created_secret_2");
    runtime
        .test(redirect, viewer.clone())
        .await
        .unwrap()
        .assert_see("kx_created_secret_2");
    runtime
        .test(redirect, viewer)
        .await
        .unwrap()
        .assert_dont_see("kx_created_secret_2");
    assert!(keys.secrets.is_empty());
}
