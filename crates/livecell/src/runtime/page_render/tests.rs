use super::auto_diff::{count_auto_slots, diff_auto_slots};
use super::{encode_json_script, PatchHistoryRing};
use crate::{JsonPatchFrame, PatchOp};
use proptest::prelude::*;
use serde_json::json;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn element_anchors_reserve_every_id_before_the_following_text(
        slots in prop::collection::btree_set(0u32..100, 1..10),
        descending in any::<bool>(),
    ) {
        let slot = *slots.last().unwrap() + 1;
        let mut ids = slots.iter().map(u32::to_string).collect::<Vec<_>>();
        if descending {
            ids.reverse();
        }
        let old = format!(r#"<i title="a > b" data-kx-s="{}"></i><!--kx:t-->old<!--/kx:t-->"#, ids.join(","));
        let new = old.replace("old", "new");
        prop_assert_eq!(diff_auto_slots(&old, &new), Some(vec![PatchOp::SetText { slot, text: "new".into() }]));
    }

    #[test]
    fn repeated_nested_block_ids_leave_the_next_text_in_the_outer_scope(
        id in 0u32..100,
        depth in 1usize..8,
        children in 0usize..6,
    ) {
        let open = format!("<!--kx:b:{id}-->").repeat(depth);
        let body = "<b><!--kx:t-->nested<!--/kx:t--></b>".repeat(children);
        let close = format!("<!--/kx:b:{id}-->").repeat(depth);
        let old = format!("{open}{body}{close}<p><!--kx:t-->old<!--/kx:t--></p>");
        let new = old.replace("old", "new");
        prop_assert_eq!(diff_auto_slots(&old, &new), Some(vec![
            PatchOp::SetText { slot: id + 1, text: "new".into() },
        ]));
    }

    #[test]
    fn automatic_edits_match_the_requested_attributes_and_text(
        edits in prop::collection::vec(
            (prop::option::of("[a-z中🚀]{0,10}"), any::<bool>(), "[a-z中🚀]{0,12}"), 1..16,
        ),
    ) {
        let button = |title: &Option<String>, disabled, label: &str| {
            let title = title.as_ref().map_or_else(String::new, |t| format!(r#" title="{t}&amp;""#));
            let disabled = if disabled { " disabled" } else { "" };
            format!(r#"<button data-kx-s="0"{title}{disabled}><!--kx:t-->{label}&lt;<!--/kx:t--></button>"#)
        };
        let mut before = (None, false, String::new());
        for after in edits {
            let old = button(&before.0, before.1, &before.2);
            let new = button(&after.0, after.1, &after.2);
            let mut expected = Vec::new();
            if before.0 != after.0 {
                expected.push(match &after.0 {
                    Some(t) => PatchOp::SetAttr {
                        slot: 0, name: "title".into(), value: format!("{t}&"), force: false,
                    },
                    None => PatchOp::RemoveAttr { slot: 0, name: "title".into() },
                });
            }
            if before.1 != after.1 {
                expected.push(PatchOp::SetBoolProp { slot: 0, name: "disabled".into(), enabled: after.1 });
            }
            if before.2 != after.2 {
                expected.push(PatchOp::SetText { slot: 1, text: format!("{}<", after.2) });
            }
            let actual = diff_auto_slots(&old, &new).expect("属性和文本编辑应能增量更新");
            prop_assert_eq!(actual.len(), expected.len());
            for op in expected {
                prop_assert!(actual.contains(&op), "{op:?} 未出现在 {actual:?} 中");
            }
            prop_assert!(diff_auto_slots(&old, &new.replace("button", "section")).is_none());
            before = after;
        }
    }

    #[test]
    fn raw_text_decoys_never_shift_following_numeric_entity_updates(
        tags in prop::collection::vec(
            prop::sample::select(vec!["noscript", "iframe", "noembed", "noframes", "xmp"]), 1..6,
        ),
        code in 0xa0u32..0xd800,
        hex in any::<bool>(),
    ) {
        let mut prefix = String::new();
        for tag in tags {
            prefix.push_str(&format!("<{tag}></{tag}-extra><!--kx:t-->x<!--/kx:t--></{tag}>"));
        }
        let render = |text: &str| format!("{prefix}<p><!--kx:t-->{text}<!--/kx:t--></p>");
        let entity = if hex { format!("&#x{code:X};") } else { format!("&#{code};") };
        let old = render("old");
        let text = char::from_u32(code).unwrap().to_string();
        prop_assert_eq!(diff_auto_slots(&old, &render(&entity)), Some(vec![PatchOp::SetText { slot: 0, text }]));
        prop_assert!(diff_auto_slots(&old, &render("&nbsp;")).is_none());
    }

    #[test]
    fn short_comments_and_truncated_anchors_never_leave_a_patch_target(
        id in 0u32..100,
        content in "[a-z中🚀]{0,12}",
        comment in prop::sample::select(vec!["<!-->", "<!--->"]),
    ) {
        for anchor in ["t".to_owned(), format!("b:{id}")] {
            let html = format!("<!--kx:{anchor}-->{content}{comment}<!--/kx:{anchor}-->");
            for end in html.char_indices().map(|(i, _)| i).chain([html.len()]) {
                let prefix = &html[..end];
                prop_assert_eq!(count_auto_slots(prefix), 0);
                prop_assert_eq!(diff_auto_slots(prefix, prefix), None);
            }
        }
    }

    #[test]
    fn custom_elements_preserve_inner_and_following_text_slots(
        prefix in prop::sample::select(vec!["style", "title", "textarea", "script", "iframe", "noscript"]),
        suffix in "[-:][a-z]{1,8}",
        items in 1u32..16,
        pick in any::<u32>(),
    ) {
        let index = pick % items;
        let tag = format!("{prefix}{suffix}");
        let mut old = String::new();
        for i in 0..items {
            old.push_str(&format!("<{tag}><!--kx:t-->t{i}!<!--/kx:t--></{tag}>"));
        }
        old.push_str("<p><!--kx:t-->end<!--/kx:t--></p>");
        let new = old.replace(&format!("t{index}!"), "inner").replace(">end<", ">after<");
        prop_assert_eq!(diff_auto_slots(&old, &new), Some(vec![
            PatchOp::SetText { slot: index, text: "inner".into() },
            PatchOp::SetText { slot: items, text: "after".into() },
        ]));
    }
}

#[test]
fn renders_store_script_with_stable_morph_key() {
    let html = encode_json_script(&json!({"name": "alice"}), 1024).unwrap();
    assert_eq!(
        html,
        "<script type=\"application/json\" data-livecell-store data-livecell-key=\"lc-store\">{\"name\":\"alice\"}</script>"
    );
}

#[test]
fn escapes_end_tag_and_comment_openers_inside_strings() {
    let body = encode_json_script(
        &json!({"evil": "</script>alert(1)", "html": "<!-- injected"}),
        4096,
    )
    .unwrap();
    assert!(body.contains("\\u003c/script>alert(1)"));
    assert!(body.contains("\\u003c!-- injected"));
    assert!(!body.contains("</script>alert"));
    let payload = body
        .split_once('>')
        .map(|(_, rest)| rest)
        .and_then(|rest| rest.rsplit_once("</script>"))
        .map(|(json, _)| json)
        .expect("store script body");
    let parsed: serde_json::Value =
        serde_json::from_str(payload).expect("escaped body is still valid JSON");
    assert_eq!(parsed["evil"], json!("</script>alert(1)"));
    assert_eq!(parsed["html"], json!("<!-- injected"));
}

#[test]
fn skips_snapshot_over_the_byte_budget() {
    let store = json!({"name": "a".repeat(64)});
    assert!(encode_json_script(&store, 16).is_none());
    assert!(encode_json_script(&store, 256).is_some());
}

#[test]
fn patch_history_ring_replays_in_window_and_falls_back_when_evicted() {
    let mut ring = PatchHistoryRing::new(2, 4096);
    for seq in 0..3u32 {
        ring.push(
            JsonPatchFrame {
                base_seq: seq,
                next_seq: seq + 1,
                templates: Vec::new(),
                ops: vec![PatchOp::SetText {
                    slot: 0,
                    text: format!("v{}", seq + 1),
                }],
            },
            Vec::new(),
        );
    }
    assert!(ring.replay_since(0, 3).is_none());
    let (replayed, _) = ring.replay_since(1, 3).expect("in-window replay");
    assert_eq!(replayed.len(), 2);
    assert_eq!(replayed[0].next_seq, 2);
    assert_eq!(replayed[1].next_seq, 3);
    assert!(ring.replay_since(3, 3).expect("up-to-date").0.is_empty());
    assert!(ring.replay_since(4, 3).is_none());
    ring.reset_evicted(3);
    assert!(ring.replay_since(1, 3).is_none());
    assert!(ring.replay_since(3, 3).expect("after reset").0.is_empty());
}

#[test]
fn diff_auto_slots_handles_entities_raw_text_and_structural_fallbacks() {
    let old = "<div><h1><!--kx:t-->A &amp; B<!--/kx:t--></h1><textarea><!--kx:t-->raw<!--/kx:t--></textarea><p><!--kx:t-->ok<!--/kx:t--></p></div>";
    let new = "<div><h1><!--kx:t-->C &lt; D<!--/kx:t--></h1><textarea><!--kx:t-->raw<!--/kx:t--></textarea><p><!--kx:t-->ok<!--/kx:t--></p></div>";
    let ops = diff_auto_slots(old, new).expect("only text slot 0 changed");
    assert_eq!(
        ops,
        vec![PatchOp::SetText {
            slot: 0,
            text: "C < D".into(),
        }]
    );

    let changed_textarea = old.replace("raw", "edited");
    assert!(diff_auto_slots(old, &changed_textarea).is_none());

    assert!(diff_auto_slots("<div>1</div>", "<div>2</div>").is_none());

    let raw_in_slot = "<div><!--kx:t--><b>hi</b><!--/kx:t--></div>";
    assert!(diff_auto_slots("<div><!--kx:t-->hi<!--/kx:t--></div>", raw_in_slot).is_none());
}

#[test]
fn diff_auto_slots_supports_data_kx_s_attributes_and_bool_props() {
    let old = r#"<form class="form" data-kx-s="0"><input name="title" value="Old" data-kx-s="1"><button type="submit" data-kx-s="2"><!--kx:t-->Save<!--/kx:t--></button></form>"#;
    let new = r#"<form class="form dirty" data-kxed-unsaved="" data-kx-s="0"><input name="title" value="New &amp; Improved" aria-invalid="true" disabled data-kx-s="1"><button type="submit" disabled data-kx-s="2"><!--kx:t-->Saving<!--/kx:t--></button></form>"#;
    let ops = diff_auto_slots(old, new).expect("attribute + bool prop + text diff");
    assert_eq!(
        ops,
        vec![
            PatchOp::SetAttr {
                slot: 0,
                name: "class".into(),
                value: "form dirty".into(),
                force: false,
            },
            PatchOp::SetAttr {
                slot: 0,
                name: "data-kxed-unsaved".into(),
                value: String::new(),
                force: false,
            },
            PatchOp::SetAttr {
                slot: 1,
                name: "value".into(),
                value: "New & Improved".into(),
                force: false,
            },
            PatchOp::SetAttr {
                slot: 1,
                name: "aria-invalid".into(),
                value: "true".into(),
                force: false,
            },
            PatchOp::SetBoolProp {
                slot: 1,
                name: "disabled".into(),
                enabled: true,
            },
            PatchOp::SetBoolProp {
                slot: 2,
                name: "disabled".into(),
                enabled: true,
            },
            PatchOp::SetText {
                slot: 3,
                text: "Saving".into(),
            },
        ]
    );

    let cleared = diff_auto_slots(new, old).expect("reverse diff removes attrs and bool props");
    assert!(cleared.contains(&PatchOp::RemoveAttr {
        slot: 0,
        name: "data-kxed-unsaved".into(),
    }));
    assert!(cleared.contains(&PatchOp::RemoveAttr {
        slot: 1,
        name: "aria-invalid".into(),
    }));
    assert!(cleared.contains(&PatchOp::SetBoolProp {
        slot: 1,
        name: "disabled".into(),
        enabled: false,
    }));
}

#[test]
fn diff_auto_slots_skips_unchanged_embedded_lazy_subtrees_and_replaces_blocks() {
    let nav = "<!--kx:t--><nav><img src=\"/logo.svg\" data-kx-s=\"0\"><a href=\"/\"><!--kx:t-->Home<!--/kx:t--></a></nav><!--/kx:t-->";
    let old = format!(
        "<section>{nav}<button><!--kx:t-->Count 0<!--/kx:t--></button><!--kx:b:2--><!--/kx:b:2--></section>"
    );
    let new = format!(
        "<section>{nav}<button><!--kx:t-->Count 1<!--/kx:t--></button><!--kx:b:2--><p class=\"err\">Required</p><!--/kx:b:2--></section>"
    );
    let ops = diff_auto_slots(&old, &new).expect("skips unchanged nav and patches counter + block");
    assert_eq!(
        ops,
        vec![
            PatchOp::SetText {
                slot: 1,
                text: "Count 1".into(),
            },
            PatchOp::ReplaceBlock {
                slot: 2,
                html: "<p class=\"err\">Required</p>".into(),
            },
        ]
    );
    assert_eq!(count_auto_slots(&old), 2);
}

#[test]
fn diff_auto_slots_guards_template_mutations_unsafe_attrs_and_duplicate_slots() {
    // Template unchanged: slot after template shifts past template's data-kx-s="0"
    let tpl_old = r#"<div><template><i title="hidden" data-kx-s="0"></i></template><p><!--kx:t-->A<!--/kx:t--></p></div>"#;
    let tpl_new = r#"<div><template><i title="hidden" data-kx-s="0"></i></template><p><!--kx:t-->A2<!--/kx:t--></p></div>"#;
    assert_eq!(
        diff_auto_slots(tpl_old, tpl_new),
        Some(vec![PatchOp::SetText {
            slot: 1,
            text: "A2".into(),
        }])
    );

    // Template content changed: falls back to Morph
    let tpl_mut = r#"<div><template><i title="shown" data-kx-s="0"></i></template><p><!--kx:t-->A<!--/kx:t--></p></div>"#;
    assert!(diff_auto_slots(tpl_old, tpl_mut).is_none());

    // Unsafe javascript: URL or on* attribute falls back to Morph
    let safe_a = r#"<a href="/ok" data-kx-s="0">x</a>"#;
    let evil_a = r#"<a href="javascript:alert(1)" data-kx-s="0">x</a>"#;
    assert!(diff_auto_slots(safe_a, evil_a).is_none());
    let evil_on = r#"<a href="/ok" onclick="alert(1)" data-kx-s="0">x</a>"#;
    assert!(diff_auto_slots(safe_a, evil_on).is_none());

    // Duplicate slot IDs in the same scope fall back to Morph when targeted
    let dup_old = r#"<div><input value="a" data-kx-s="0"><input value="b" data-kx-s="0"></div>"#;
    let dup_new = r#"<div><input value="a2" data-kx-s="0"><input value="b" data-kx-s="0"></div>"#;
    assert!(diff_auto_slots(dup_old, dup_new).is_none());
}
