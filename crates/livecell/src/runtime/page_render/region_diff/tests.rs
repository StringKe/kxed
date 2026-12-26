use super::*;

#[test]
fn identical_html_emits_zero_ops() {
    let html = r#"<div id="lc-p1"><main id="main"><p>hello</p></main></div>"#;
    assert_eq!(diff_html_regions(html, html), Some(vec![]));
}

#[test]
fn single_field_change_patches_only_that_field_and_store_script() {
    let old = r#"<div id="lc-p1"><aside id="sidebar">big sidebar</aside><main id="main"><div data-livecell-key="field:name"><span>old</span></div></main><script type="application/json" data-livecell-store data-livecell-key="lc-store">{"name":"old"}</script></div>"#;
    let new = r#"<div id="lc-p1"><aside id="sidebar">big sidebar</aside><main id="main"><div data-livecell-key="field:name"><span>new</span></div></main><script type="application/json" data-livecell-store data-livecell-key="lc-store">{"name":"new"}</script></div>"#;
    let ops = diff_html_regions(old, new).expect("region diff should succeed");
    assert_eq!(ops.len(), 2);
    assert!(matches!(
        &ops[0],
        PatchOp::RegionPatch { target, html }
            if target == "key:field:name" && html.contains("new") && !html.contains("sidebar")
    ));
    assert!(matches!(
        &ops[1],
        PatchOp::RegionPatch { target, .. } if target == "key:lc-store"
    ));
}

#[test]
fn modal_open_and_close_insert_and_remove_only_modal_region() {
    let closed = r#"<div id="lc-p1"><main id="main"><p>body</p></main></div>"#;
    let opened = r#"<div id="lc-p1"><main id="main"><p>body</p></main><div data-livecell-key="modal:edit">dialog</div></div>"#;
    let open_ops = diff_html_regions(closed, opened).expect("open modal diff");
    assert_eq!(
        open_ops,
        vec![PatchOp::RegionInsert {
            parent: "id:lc-p1".into(),
            before: None,
            html: r#"<div data-livecell-key="modal:edit">dialog</div>"#.into(),
        }]
    );
    let close_ops = diff_html_regions(opened, closed).expect("close modal diff");
    assert_eq!(
        close_ops,
        vec![PatchOp::RegionRemove {
            target: "key:modal:edit".into(),
        }]
    );
}

#[test]
fn duplicate_keys_bubble_up_or_fail_closed() {
    let old = r#"<div id="lc-p1"><div data-livecell-key="dup">a</div><div data-livecell-key="dup">b</div></div>"#;
    let new = r#"<div id="lc-p1"><div data-livecell-key="dup">a2</div><div data-livecell-key="dup">b</div></div>"#;
    assert_eq!(diff_html_regions(old, new), None);
}

#[test]
fn keyed_table_rows_reorder_and_update_without_full_page() {
    let old = r#"<div id="lc-p1"><tbody data-livecell-key="tbl-body"><tr data-livecell-key="r1"><td>1</td></tr><tr data-livecell-key="r2"><td>2</td></tr></tbody></div>"#;
    let new = r#"<div id="lc-p1"><tbody data-livecell-key="tbl-body"><tr data-livecell-key="r2"><td>2-updated</td></tr><tr data-livecell-key="r1"><td>1</td></tr></tbody></div>"#;
    let ops = diff_html_regions(old, new).expect("table reorder diff");
    assert!(
        ops.iter()
            .any(|op| matches!(op, PatchOp::RegionMove { target, .. } if target == "key:r2"))
    );
    assert!(ops.iter().any(
        |op| matches!(op, PatchOp::RegionPatch { target, html } if target == "key:r2" && html.contains("2-updated"))
    ));
    assert!(
        !ops.iter()
            .any(|op| matches!(op, PatchOp::RegionPatch { target, .. } if target == "key:r1"))
    );
}
