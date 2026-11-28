use super::*;

#[tokio::test]
async fn checking_a_parent_conducts_to_children_and_unchecking_one_leaves_it_mixed() {
    let runtime = runtime(Calls::default());
    let mut page = runtime.test("/files", Viewer::anonymous()).await.unwrap();
    let checked = page
        .call("$tree.files.$check", [json!("docs")])
        .await
        .unwrap();
    let store = snapshot(morph_html(checked));
    assert_eq!(
        store["$tree"]["files"]["checked"],
        json!(["docs", "readme", "guide"])
    );

    let partial = page
        .call("$tree.files.$check", [json!("guide")])
        .await
        .unwrap();
    let html = morph_html(partial);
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
    let mut page = runtime.test("/files", Viewer::anonymous()).await.unwrap();
    let response = page
        .set("field:$tree.files.expanded", ["ghost", "docs"])
        .sync()
        .await
        .unwrap();
    let html = morph_html(response);
    assert_eq!(
        snapshot(html)["$tree"]["files"]["expanded"],
        json!(["docs"])
    );
    assert!(html.contains("data-kxed-tree-id=\"readme\""), "{html}");
}

#[tokio::test]
async fn tree_select_rejects_unknown_ids_and_writes_selected_ids() {
    let runtime = runtime(Calls::default());
    let mut page = runtime
        .test("/category", Viewer::anonymous())
        .await
        .unwrap();
    let forged = page.set("field:category", "ghost").sync().await.unwrap();
    let html = morph_html(forged);
    assert_eq!(snapshot(html)["category"], Value::Null, "{html}");
    assert!(!html.contains("ghost"), "{html}");

    let picked = page
        .call("$tree.category.$select", [json!("b")])
        .await
        .unwrap();
    let html = morph_html(picked);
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
    let mut page = owner.test("/files", viewer).await.unwrap();
    let expanded = page
        .call("$tree.files.$expand", [json!("docs")])
        .await
        .unwrap();
    let store = snapshot(morph_html(expanded));

    let survivor = runtime(Calls::default());
    let remounted = page
        .set("field:$tree", store["$tree"].clone())
        .remount_on(&survivor, "/files")
        .await
        .unwrap();
    let html = remounted.html();
    assert!(
        item_tag(html, "docs").contains("aria-expanded=\"true\""),
        "{html}"
    );
    assert!(html.contains("data-kxed-tree-id=\"guide\""), "{html}");
}
