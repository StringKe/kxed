use super::auto_diff::{count_auto_slots, diff_auto_slots};
use super::html::html_unescape;
use super::scan::{next_scan_event, ScanEvent, ScanState};
use crate::PatchOp;

fn measure_scan_bytes(html: &str) -> (u32, usize) {
    let mut pos = 0;
    let mut state = ScanState::default();
    let mut count = 0u32;
    loop {
        match next_scan_event(html, pos, &mut state) {
            ScanEvent::TextSlot {
                next_pos,
                in_template,
                ..
            }
            | ScanEvent::ElementSlot {
                next_pos,
                in_template,
                ..
            } => {
                if !in_template {
                    count += 1;
                }
                pos = next_pos;
            }
            ScanEvent::Block {
                block_id,
                next_pos,
                in_template,
                ..
            } => {
                if block_id.is_some() && !in_template {
                    count += 1;
                }
                pos = next_pos;
            }
            ScanEvent::EmbeddedSubtree { next_pos, .. } => {
                pos = next_pos;
            }
            ScanEvent::End => return (count, state.scanned_bytes),
            ScanEvent::Abort => return (0, state.scanned_bytes),
        }
    }
}

fn build_sibling_blocks(count: usize, last_val: &str) -> String {
    let mut out = String::with_capacity(count * 40 + 16);
    out.push_str("<div>");
    for i in 0..count {
        let val = if i + 1 == count { last_val } else { "A" };
        out.push_str(&format!("<!--kx:b:{i}--><i>{val}</i><!--/kx:b:{i}-->"));
    }
    out.push_str("</div>");
    out
}

#[test]
fn auto_noscript_and_raw_text_tags_keep_following_slot_indices() {
    let old = r#"<div><noscript><i title="hidden" data-kx-s="0"></i></noscript><p><!--kx:t-->A<!--/kx:t--></p><p><!--kx:t-->B<!--/kx:t--></p></div>"#;
    let new = r#"<div><noscript><i title="hidden" data-kx-s="0"></i></noscript><p><!--kx:t-->A2<!--/kx:t--></p><p><!--kx:t-->B<!--/kx:t--></p></div>"#;
    assert_eq!(count_auto_slots(old), 2);
    assert_eq!(
        diff_auto_slots(old, new),
        Some(vec![PatchOp::SetText {
            slot: 0,
            text: "A2".into(),
        }])
    );

    // `<noscript>` 内部变更保守回退 Morph
    let mutated_noscript = r#"<div><noscript><i title="shown" data-kx-s="0"></i></noscript><p><!--kx:t-->A<!--/kx:t--></p><p><!--kx:t-->B<!--/kx:t--></p></div>"#;
    assert!(diff_auto_slots(old, mutated_noscript).is_none());

    // 闭合标签前缀重合（`</noscript-foo>`）不会提前结束原始文本段
    let decoy_old = r#"<div><noscript></noscript-foo><i data-kx-s="0"></i></noscript><p><!--kx:t-->A<!--/kx:t--></p></div>"#;
    let decoy_new = r#"<div><noscript></noscript-foo><i data-kx-s="0"></i></noscript><p><!--kx:t-->A2<!--/kx:t--></p></div>"#;
    assert_eq!(
        diff_auto_slots(decoy_old, decoy_new),
        Some(vec![PatchOp::SetText {
            slot: 0,
            text: "A2".into(),
        }])
    );

    // 同类原始文本标签（iframe / noembed / noframes / xmp）保持一致
    for tag in ["iframe", "noembed", "noframes", "xmp"] {
        let a = format!(
            r#"<div><{tag}><i data-kx-s="0"></i></{tag}><p><!--kx:t-->A<!--/kx:t--></p></div>"#
        );
        let b = format!(
            r#"<div><{tag}><i data-kx-s="0"></i></{tag}><p><!--kx:t-->B<!--/kx:t--></p></div>"#
        );
        assert_eq!(
            diff_auto_slots(&a, &b),
            Some(vec![PatchOp::SetText {
                slot: 0,
                text: "B".into(),
            }]),
            "tag <{tag}> should not shift following slot index"
        );
    }
}

#[test]
fn entities_distinguish_escaped_text_numeric_named_and_unknown_entities() {
    // 普通转义文本与安全数值实体走 SetText
    assert_eq!(html_unescape("A &amp; B"), Some("A & B".into()));
    assert_eq!(html_unescape("A&amp;nbsp;B"), Some("A&nbsp;B".into()));
    assert_eq!(html_unescape("A&#160;B"), Some("A\u{00A0}B".into()));
    assert_eq!(html_unescape("A&#xA0;B"), Some("A\u{00A0}B".into()));
    assert_eq!(html_unescape("A&#x1F600;B"), Some("A\u{1F600}B".into()));

    // 命名实体、未知实体、C1 映射区、NUL 与无分号实体回退 None
    for raw in [
        "A&nbsp;B",
        "A&copy;B",
        "A&notanentity;B",
        "A&#0;B",
        "A&#128;B",
        "A&#160 B",
        "A & B",
    ] {
        assert_eq!(html_unescape(raw), None, "expected None for {raw}");
    }

    let base = "<article><p><!--kx:t-->old<!--/kx:t--></p></article>";
    // 普通转义字面量 `A&nbsp;B` -> SetText("A&nbsp;B")
    let escaped = "<article><p><!--kx:t-->A&amp;nbsp;B<!--/kx:t--></p></article>";
    assert_eq!(
        diff_auto_slots(base, escaped),
        Some(vec![PatchOp::SetText {
            slot: 0,
            text: "A&nbsp;B".into(),
        }])
    );

    // 数值实体 `A&#160;B` -> SetText("A\u{00A0}B")
    let numeric = "<article><p><!--kx:t-->A&#160;B<!--/kx:t--></p></article>";
    assert_eq!(
        diff_auto_slots(base, numeric),
        Some(vec![PatchOp::SetText {
            slot: 0,
            text: "A\u{00A0}B".into(),
        }])
    );

    // PreEscaped 命名实体与未知实体 -> 回退 Morph
    let named = "<article><p><!--kx:t-->A&nbsp;B<!--/kx:t--></p></article>";
    assert!(diff_auto_slots(base, named).is_none());
    let unknown = "<article><p><!--kx:t-->A&notanentity;B<!--/kx:t--></p></article>";
    assert!(diff_auto_slots(base, unknown).is_none());

    // 属性中的命名实体同样回退 Morph
    let attr_old = r#"<span title="old" data-kx-s="0">x</span>"#;
    let attr_named = r#"<span title="A&nbsp;B" data-kx-s="0">x</span>"#;
    assert!(diff_auto_slots(attr_old, attr_named).is_none());
}

#[test]
fn scanner_sibling_blocks_scale_linearly_and_diff_correctly() {
    let mut work_800 = 0usize;
    let mut work_3200 = 0usize;
    for n in [800usize, 1_600, 3_200] {
        let old = build_sibling_blocks(n, "A");
        let new = build_sibling_blocks(n, "B");
        let (slots, scanned) = measure_scan_bytes(&old);
        assert_eq!(slots, n as u32);
        assert!(
            scanned <= old.len() * 2,
            "scanner work must be O(N): n={n}, len={}, scanned={scanned}",
            old.len()
        );
        if n == 800 {
            work_800 = scanned;
        }
        if n == 3_200 {
            work_3200 = scanned;
        }
        let ops = diff_auto_slots(&old, &new).expect("single last-block replace");
        assert_eq!(
            ops,
            vec![PatchOp::ReplaceBlock {
                slot: (n - 1) as u32,
                html: "<i>B</i>".into(),
            }]
        );
    }
    // 规模扩大 4 倍，线性工作量增幅约 4 倍（绝不会接近二次的 16 倍）
    assert!(
        work_3200 <= work_800 * 5,
        "expected linear scaling: work_800={work_800}, work_3200={work_3200}"
    );
}

#[test]
fn scanner_handles_nested_same_id_missing_close_template_and_decoy_closes() {
    // 同 ID 嵌套块正确配对
    let nested_old =
        "<div><!--kx:b:0-->outer<!--kx:b:0-->inner<!--/kx:b:0-->tail<!--/kx:b:0--></div>";
    let nested_new =
        "<div><!--kx:b:0-->outer<!--kx:b:0-->changed<!--/kx:b:0-->tail<!--/kx:b:0--></div>";
    assert_eq!(count_auto_slots(nested_old), 1);
    assert_eq!(
        diff_auto_slots(nested_old, nested_new),
        Some(vec![PatchOp::ReplaceBlock {
            slot: 0,
            html: "outer<!--kx:b:0-->changed<!--/kx:b:0-->tail".into(),
        }])
    );

    // 缺少结束锚点安全中止
    let unclosed = "<div><!--kx:b:0--><i>A</i></div>";
    assert_eq!(count_auto_slots(unclosed), 0);
    assert!(diff_auto_slots(unclosed, unclosed).is_none());

    // `<template>` 内块不计入可补丁槽位，变化回退 Morph，不变时跳过
    let tpl_old = "<div><template><!--kx:b:0--><i>A</i><!--/kx:b:0--></template><p><!--kx:t-->ok<!--/kx:t--></p></div>";
    let tpl_text = "<div><template><!--kx:b:0--><i>A</i><!--/kx:b:0--></template><p><!--kx:t-->ok2<!--/kx:t--></p></div>";
    let tpl_mut = "<div><template><!--kx:b:0--><i>B</i><!--/kx:b:0--></template><p><!--kx:t-->ok<!--/kx:t--></p></div>";
    assert_eq!(count_auto_slots(tpl_old), 1);
    assert_eq!(
        diff_auto_slots(tpl_old, tpl_text),
        Some(vec![PatchOp::SetText {
            slot: 1,
            text: "ok2".into(),
        }])
    );
    assert!(diff_auto_slots(tpl_old, tpl_mut).is_none());

    // 块内部 raw text 与属性引号里的假闭合注释不提前结束块
    let decoy_old = r#"<div><!--kx:b:0--><script>const s = "<!--/kx:b:0-->";</script><i title="<!--/kx:b:0-->">A</i><!--/kx:b:0--></div>"#;
    let decoy_new = r#"<div><!--kx:b:0--><script>const s = "<!--/kx:b:0-->";</script><i title="<!--/kx:b:0-->">B</i><!--/kx:b:0--></div>"#;
    assert_eq!(
        diff_auto_slots(decoy_old, decoy_new),
        Some(vec![PatchOp::ReplaceBlock {
            slot: 0,
            html: r#"<script>const s = "<!--/kx:b:0-->";</script><i title="<!--/kx:b:0-->">B</i>"#
                .into(),
        }])
    );
}

#[test]
fn custom_elements_sharing_raw_text_prefixes_do_not_skip_inner_slots() {
    let old = r#"<div><textarea-group><p><!--kx:t-->label<!--/kx:t--></p><textarea></textarea></textarea-group><p><!--kx:t-->A<!--/kx:t--></p></div>"#;
    let new = r#"<div><textarea-group><p><!--kx:t-->label<!--/kx:t--></p><textarea></textarea></textarea-group><p><!--kx:t-->A2<!--/kx:t--></p></div>"#;
    assert_eq!(count_auto_slots(old), 2);
    assert_eq!(
        diff_auto_slots(old, new),
        Some(vec![PatchOp::SetText {
            slot: 1,
            text: "A2".into(),
        }])
    );

    let panel_old = r#"<div><style-panel><span title="v1" data-kx-s="0"><!--kx:t-->head<!--/kx:t--></span></style-panel><p><!--kx:t-->A<!--/kx:t--></p><p><!--kx:t-->B<!--/kx:t--></p></div>"#;
    let panel_new = r#"<div><style-panel><span title="v2" data-kx-s="0"><!--kx:t-->head<!--/kx:t--></span></style-panel><p><!--kx:t-->A2<!--/kx:t--></p><p><!--kx:t-->B<!--/kx:t--></p></div>"#;
    assert_eq!(count_auto_slots(panel_old), 4);
    assert_eq!(
        diff_auto_slots(panel_old, panel_new),
        Some(vec![
            PatchOp::SetAttr {
                slot: 0,
                name: "title".into(),
                value: "v2".into(),
                force: false,
            },
            PatchOp::SetText {
                slot: 2,
                text: "A2".into(),
            },
        ])
    );

    // 块与嵌入子树内的自定义元素同样不误判为 raw-text 标签
    let block_old = r#"<div><!--kx:b:0--><script-runner><p>A</p></script-runner><!--/kx:b:0--><noscript-box><p><!--kx:t-->X<!--/kx:t--></p></noscript-box><iframe-card><p><!--kx:t-->Y<!--/kx:t--></p></iframe-card></div>"#;
    let block_new = r#"<div><!--kx:b:0--><script-runner><p>A</p></script-runner><!--/kx:b:0--><noscript-box><p><!--kx:t-->X2<!--/kx:t--></p></noscript-box><iframe-card><p><!--kx:t-->Y<!--/kx:t--></p></iframe-card></div>"#;
    assert_eq!(
        diff_auto_slots(block_old, block_new),
        Some(vec![PatchOp::SetText {
            slot: 1,
            text: "X2".into(),
        }])
    );
}

#[test]
fn short_and_truncated_html_comments_never_panic() {
    let malformed = [
        "<!--kx:b:0--><!--><!--/kx:b:0-->",
        "<!--kx:t--><!--><!--/kx:t-->",
        "<!--kx:b:0--><!---><!--/kx:b:0-->",
        "<!--kx:t--><!---><!--/kx:t-->",
        "<div><!--><span><!--kx:t-->A<!--/kx:t--></span></div>",
        "<div><!---><span><!--kx:t-->A<!--/kx:t--></span></div>",
        "<!--",
        "<!-->",
        "<!--->",
    ];
    for input in malformed {
        assert_eq!(count_auto_slots(input), 0, "input={input}");
        assert!(diff_auto_slots(input, input).is_none(), "input={input}");
    }

    let sample = "<div><!--kx:b:0--><!--><!--/kx:b:0--><!--kx:t--><!---><!--/kx:t--></div>";
    for end in 0..=sample.len() {
        let prefix = &sample[..end];
        let _ = count_auto_slots(prefix);
        let _ = diff_auto_slots(prefix, prefix);
    }
}
