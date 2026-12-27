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

#[test]
fn parse_tree_handles_stray_slash_before_gt_without_hanging() {
    let old = r#"<div id="lc-p1"><div data-livecell-key="a"><img src="x"/ ></div></div>"#;
    let new = r#"<div id="lc-p1"><div data-livecell-key="a"><img src="y"/ ></div></div>"#;
    let ops = diff_html_regions(old, new).expect("stray slash inside open tag must parse");
    assert_eq!(ops.len(), 1);
    assert!(matches!(
        &ops[0],
        PatchOp::RegionPatch { target, html } if target == "key:a" && html.contains("src=\"y\"")
    ));
    let _ = parse::parse_tree(r#"<div id="a" = "b" / / ></div>"#);
}

#[test]
fn parse_tree_terminates_on_truncated_and_fuzz_html() {
    let sample = r#"<div id="lc-p1"><img src="x"/ ><template><span id="t1"></span></template><script>var a = "</script>";</script><p data-livecell-key="k1" =/ >hi</p></div>"#;
    for end in 0..=sample.len() {
        if sample.is_char_boundary(end) {
            let _ = parse::parse_tree(&sample[..end]);
        }
    }
    let alphabet = [
        "<", ">", "/", "=", "\"", "'", " ", "a", "div", "img", "<!--", "-->", "script", "template",
    ];
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    for _ in 0..200 {
        let mut s = String::new();
        for _ in 0..24 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let idx = ((seed >> 32) as usize) % alphabet.len();
            s.push_str(alphabet[idx]);
        }
        let _ = parse::parse_tree(&s);
    }
}

#[test]
fn reorder_with_insert_and_delete_never_anchors_to_newly_inserted_key() {
    let old = r#"<div id="lc-p1"><tbody id="tb"><tr data-livecell-key="r1"><td>1</td></tr><tr data-livecell-key="r2"><td>2</td></tr><tr data-livecell-key="r3"><td>3</td></tr></tbody></div>"#;
    let new = r#"<div id="lc-p1"><tbody id="tb"><tr data-livecell-key="r3"><td>3</td></tr><tr data-livecell-key="r4"><td>4</td></tr><tr data-livecell-key="r1"><td>1</td></tr><tr data-livecell-key="r5"><td>5</td></tr></tbody></div>"#;
    let ops = diff_html_regions(old, new).expect("reorder + insert + delete must succeed");
    let pre_existing = ["key:r1", "key:r2", "key:r3"];
    for op in &ops {
        match op {
            PatchOp::RegionMove {
                before: Some(b), ..
            }
            | PatchOp::RegionInsert {
                before: Some(b), ..
            } => {
                assert!(
                    pre_existing.contains(&b.as_str()),
                    "before anchor {b} must exist in pre-patch DOM, ops={ops:?}"
                );
            }
            _ => {}
        }
    }
}

#[test]
fn template_contents_excluded_and_dual_id_key_counted_for_uniqueness() {
    // `<template>` 内部同 key 不应干扰可见树唯一性
    let old_tpl = r#"<div id="lc-p1"><template><span data-livecell-key="k1">tpl</span></template><span data-livecell-key="k1">old</span></div>"#;
    let new_tpl = r#"<div id="lc-p1"><template><span data-livecell-key="k1">tpl</span></template><span data-livecell-key="k1">new</span></div>"#;
    let ops = diff_html_regions(old_tpl, new_tpl).expect("template key must not conflict");
    assert_eq!(ops.len(), 1);
    assert!(matches!(&ops[0], PatchOp::RegionPatch { target, .. } if target == "key:k1"));

    // 元素 A 同时带 id="x" 和 key="k1"，元素 B 带 key="k1"：服务端必须把 key:k1 计为 2，不发出 key:k1 补丁
    let old_dual = r#"<div id="lc-p1"><div id="x" data-livecell-key="k1">a</div><div data-livecell-key="k1">b1</div></div>"#;
    let new_dual = r#"<div id="lc-p1"><div id="x" data-livecell-key="k1">a</div><div data-livecell-key="k1">b2</div></div>"#;
    assert_eq!(diff_html_regions(old_dual, new_dual), None);
}

#[test]
fn large_batch_interleaved_inserts_preserve_forward_order_and_surviving_anchors() {
    let mut old = String::from(r#"<div id="lc-p1"><ul id="list">"#);
    old.push_str(r#"<li data-livecell-key="s0">s0</li>"#);
    old.push_str(r#"<li data-livecell-key="s1">s1</li>"#);
    old.push_str(r#"<li data-livecell-key="s2">s2</li>"#);
    old.push_str("</ul></div>");

    let mut new = String::from(r#"<div id="lc-p1"><ul id="list">"#);
    for i in 0..200 {
        new.push_str(&format!(r#"<li data-livecell-key="a{i}">a{i}</li>"#));
    }
    new.push_str(r#"<li data-livecell-key="s0">s0</li>"#);
    for i in 0..200 {
        new.push_str(&format!(r#"<li data-livecell-key="b{i}">b{i}</li>"#));
    }
    new.push_str(r#"<li data-livecell-key="s1">s1</li>"#);
    for i in 0..200 {
        new.push_str(&format!(r#"<li data-livecell-key="c{i}">c{i}</li>"#));
    }
    new.push_str(r#"<li data-livecell-key="s2">s2</li>"#);
    new.push_str("</ul></div>");

    let ops = diff_html_regions(&old, &new).expect("batch insert diff must succeed");
    assert_eq!(ops.len(), 600);
    for (idx, op) in ops.iter().enumerate() {
        let (expected_before, expected_key) = if idx < 200 {
            ("key:s0", format!("a{idx}"))
        } else if idx < 400 {
            ("key:s1", format!("b{}", idx - 200))
        } else {
            ("key:s2", format!("c{}", idx - 400))
        };
        assert!(
            matches!(
                op,
                PatchOp::RegionInsert {
                    parent,
                    before: Some(b),
                    html,
                } if parent == "id:list" && b == expected_before && html.contains(&expected_key)
            ),
            "unexpected op at {idx}: {op:?}"
        );
    }
}
