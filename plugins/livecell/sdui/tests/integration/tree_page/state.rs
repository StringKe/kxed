use super::*;

#[tokio::test]
async fn checking_a_parent_conducts_to_children_and_unchecking_one_leaves_it_mixed() {
    let runtime = runtime(Calls::default());
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/files", None, viewer.clone()).await.unwrap();
    let checked = runtime
        .handle(
            call(
                &mounted,
                mounted.revision,
                "c1",
                "$tree.files.$check",
                vec![json!("docs")],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let store = snapshot(morph_html(&checked));
    assert_eq!(
        store["$tree"]["files"]["checked"],
        json!(["docs", "readme", "guide"])
    );

    let partial = runtime
        .handle(
            call(
                &mounted,
                checked.revision,
                "c2",
                "$tree.files.$check",
                vec![json!("guide")],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&partial);
    assert_eq!(
        snapshot(html)["$tree"]["files"]["checked"],
        json!(["readme"])
    );
    assert!(
        item_tag(html, "docs").contains("aria-checked=\"mixed\""),
        "{html}"
    );
}

#[tokio::test]
async fn forged_store_writes_keep_only_ids_that_exist_in_the_tree() {
    let runtime = runtime(Calls::default());
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/files", None, viewer.clone()).await.unwrap();
    let forged = update(
        &mounted,
        mounted.revision,
        "w1",
        "field:$tree.files.expanded",
        json!(["ghost", "docs"]),
    );
    let response = runtime.handle(forged, &viewer).await.unwrap();
    let html = morph_html(&response);
    assert_eq!(
        snapshot(html)["$tree"]["files"]["expanded"],
        json!(["docs"])
    );
    assert!(html.contains("data-kxed-tree-id=\"readme\""), "{html}");
}

#[tokio::test]
async fn tree_select_rejects_unknown_ids_and_writes_selected_ids() {
    let runtime = runtime(Calls::default());
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/category", None, viewer.clone())
        .await
        .unwrap();
    let forged = runtime
        .handle(
            update(
                &mounted,
                mounted.revision,
                "s1",
                "field:category",
                json!("ghost"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&forged);
    assert_eq!(snapshot(html)["category"], Value::Null, "{html}");
    assert!(!html.contains("ghost"), "{html}");

    let picked = runtime
        .handle(
            call(
                &mounted,
                forged.revision,
                "s2",
                "$tree.category.$select",
                vec![json!("b")],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&picked);
    assert_eq!(snapshot(html)["category"], json!("b"));
    assert!(
        html.contains("type=\"hidden\"") && html.contains("value=\"b\""),
        "{html}"
    );
    assert!(
        item_tag(html, "b").contains("aria-selected=\"true\""),
        "{html}"
    );
}

#[tokio::test]
async fn expansion_survives_a_remount_on_a_fresh_incarnation() {
    let owner = runtime(Calls::default());
    let viewer = Viewer::anonymous();
    let mounted = owner.mount("/files", None, viewer.clone()).await.unwrap();
    let expanded = owner
        .handle(
            call(
                &mounted,
                mounted.revision,
                "r0",
                "$tree.files.$expand",
                vec![json!("docs")],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let store = snapshot(morph_html(&expanded));

    let mut remount = message(&mounted, 9, "r1");
    remount.kind = ClientKind::Remount;
    remount.target = "/files".to_string();
    remount.updates = vec![ComponentUpdate {
        path: "field:$tree".to_string(),
        value: store["$tree"].clone(),
    }];
    let remounted = runtime(Calls::default())
        .remount(remount, &viewer, None)
        .await
        .unwrap();
    let html = morph_html(&remounted.response);
    assert!(
        item_tag(html, "docs").contains("aria-expanded=\"true\""),
        "{html}"
    );
    assert!(html.contains("data-kxed-tree-id=\"guide\""), "{html}");
}
