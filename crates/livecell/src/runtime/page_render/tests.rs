use super::auto_diff::{count_auto_slots, diff_auto_slots};
use super::{encode_json_script, PatchHistoryRing};
use crate::{JsonPatchFrame, PatchOp};
use serde_json::json;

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
