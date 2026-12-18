use super::attrs::parse_open_tag;
use super::auto_diff::{auto_hydrate_manifest, count_auto_slots, diff_auto_slots};
use crate::PatchOp;
use proptest::prelude::*;
use std::time::Instant;

fn string_slots(id: u32) -> [String; 5] {
    [
        "00".into(),
        "+1".into(),
        "01".into(),
        format!("0{id}"),
        format!("+{id}"),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn string_element_slots_cannot_address_a_numeric_patch(id in 2u32..1_000_000) {
        for slot in string_slots(id) {
            let old = format!(r#"<i data-kx-s="{slot}" title="A"></i><!--kx:t-->A<!--/kx:t-->"#);
            for new in [old.replace(">A<", ">B<"), old.replace("\"A\"", "\"B\"")] {
                prop_assert_eq!(diff_auto_slots(&old, &new), None, "{}", slot);
            }
        }
    }

    #[test]
    fn string_text_slots_cannot_address_a_numeric_patch(id in 2u32..1_000_000) {
        for slot in string_slots(id) {
            let old = format!("<!--kx:t:{slot}-->A<!--/kx:t:{slot}--><!--kx:t-->A<!--/kx:t-->");
            let new = old.replace(">A<", ">B<");
            prop_assert_eq!(diff_auto_slots(&old, &new), None, "{}", slot);
        }
    }

    #[test]
    fn string_block_ids_leave_the_next_automatic_slot_unchanged(id in 2u32..1_000_000) {
        let render = |slot: &str| format!("<!--kx:b:{slot}-->x<!--/kx:b:{slot}--><!--kx:t-->A<!--/kx:t-->");
        for slot in string_slots(id).into_iter().chain([(kxed_view::JS_MAX_SAFE_INTEGER + 1).to_string(), u128::MAX.to_string()]) {
            let old = render(&slot);
            let expected = PatchOp::SetText { slot: 0, text: "B".into() };
            prop_assert_eq!(diff_auto_slots(&old, &old.replace(">A<", ">B<")), Some(vec![expected]), "{}", slot);
            prop_assert_eq!(diff_auto_slots(&old, &old.replace(">x<", ">y<")), None);
        }
        let old = render(&id.to_string());
        let expected = PatchOp::SetText { slot: id + 1, text: "B".into() };
        prop_assert_eq!(diff_auto_slots(&old, &old.replace(">A<", ">B<")), Some(vec![expected]));
    }

    #[test]
    fn numeric_blocks_larger_than_the_wire_slot_force_a_full_refresh(
        id in (1u64 << 32)..(1u64 << 53),
    ) {
        for slot in [u64::from(u32::MAX) + 1, id, (1u64 << 53) - 1] {
            let old = format!("<!--kx:b:{slot}-->x<!--/kx:b:{slot}--><!--kx:t-->A<!--/kx:t-->");
            prop_assert_eq!(diff_auto_slots(&old, &old.replace(">A<", ">B<")), None, "{}", slot);
            prop_assert!(auto_hydrate_manifest(&old).is_none());
        }
    }

    #[test]
    fn hydration_and_text_diffs_accept_html_attribute_case_and_spacing(
        id in 0u32..100,
        label in "[a-z中🚀]{1,10}",
    ) {
        for name in ["data-kx-s", "DATA-KX-S", "DaTa-Kx-S"] {
            for separator in ["=", " =", "= ", " = ", "\t=\n"] {
                for quote in ["\"", "'", ""] {
                    let anchor = format!("{name}{separator}{quote}{id}{quote}");
                    let old = format!(r#"<i data-kx-s-extra="201" {anchor} title="a > b"></i><!--kx:t-->A<!--/kx:t-->"#);
                    let new = old.replace(">A<", &format!(">{label}<"));
                    let expected = PatchOp::SetText { slot: id + 1, text: label.clone() };
                    prop_assert_eq!(diff_auto_slots(&old, &new), Some(vec![expected]), "{}", anchor);
                    prop_assert_eq!(auto_hydrate_manifest(&old).map(|m| m.slot_count), Some(2), "{}", anchor);
                }
            }
        }
    }

    #[test]
    fn similar_names_and_quoted_values_never_claim_an_element_slot(id in 0u32..100) {
        for decoy in [
            format!(r#"x-data-kx-s="{id}""#),
            format!(r#"data-kx-s-extra="{id}""#),
            format!(r#"title='a > b data-kx-s="{id}"'"#),
            format!(r#"title="DATA-KX-S = '{id}'""#),
        ] {
            for (anchor, slot) in [("", 0), (" DaTa-Kx-S = '200'", 201)] {
                let old = format!("<i {decoy}{anchor}></i><!--kx:t-->A<!--/kx:t-->");
                let new = old.replace(">A<", ">B<");
                let expected = PatchOp::SetText { slot, text: "B".into() };
                prop_assert_eq!(diff_auto_slots(&old, &new), Some(vec![expected]), "{}", old);
                let count = if anchor.is_empty() { 1 } else { 2 };
                prop_assert_eq!(count_auto_slots(&old), count, "{}", old);
            }
        }
    }
}

fn build_many_attrs_html(count: usize, last_val: &str) -> String {
    let mut out = String::with_capacity(count * 16 + 32);
    out.push_str(r#"<div data-kx-s="0""#);
    for i in 0..count {
        let val = if i + 1 == count { last_val } else { "v" };
        out.push_str(&format!(r#" data-a{i}="{val}""#));
    }
    out.push_str("></div>");
    out
}

#[test]
fn large_attr_lists_preserve_order_case_insensitive_match_and_duplicate_rejection() {
    // 超过哈希索引阈值（>= 16）仍按 ASCII 大小写无关拒绝重复属性
    let mut dup = String::from(r#"<div data-kx-s="0""#);
    for i in 0..20 {
        dup.push_str(&format!(r#" data-k{i}="{i}""#));
    }
    dup.push_str(r#" DATA-K5="dup">"#);
    assert!(parse_open_tag(&dup).is_none());

    // 保留原始属性顺序：删除旧属性按 old 顺序，新增/变更属性按 new 顺序
    let mut old_tag = String::from(r#"<div data-kx-s="0""#);
    let mut new_tag = String::from(r#"<div data-kx-s="0""#);
    for i in 0..20 {
        if i != 18 {
            old_tag.push_str(&format!(r#" data-k{i}="v{i}""#));
        }
        if i != 3 {
            let val = if i == 10 { "changed" } else { "v" };
            let v = if i == 10 {
                val.to_owned()
            } else {
                format!("v{i}")
            };
            let name = if i == 10 {
                format!("DATA-K{i}")
            } else {
                format!("data-k{i}")
            };
            new_tag.push_str(&format!(r#" {name}="{v}""#));
        }
    }
    old_tag.push_str("></div>");
    new_tag.push_str("></div>");

    let ops = diff_auto_slots(&old_tag, &new_tag).expect("large tag attribute diff");
    assert_eq!(
        ops,
        vec![
            PatchOp::RemoveAttr {
                slot: 0,
                name: "data-k3".into(),
            },
            PatchOp::SetAttr {
                slot: 0,
                name: "DATA-K10".into(),
                value: "changed".into(),
                force: false,
            },
            PatchOp::SetAttr {
                slot: 0,
                name: "data-k18".into(),
                value: "v18".into(),
                force: false,
            },
        ]
    );
}

#[test]
fn large_single_tag_attributes_scale_linearly_in_count_and_diff() {
    let mut dur_800 = 0u128;
    let mut dur_3200 = 0u128;
    for n in [800usize, 1_600, 3_200] {
        let old = build_many_attrs_html(n, "old");
        let new = build_many_attrs_html(n, "new");
        assert_eq!(count_auto_slots(&old), 1);

        let start = Instant::now();
        let ops = diff_auto_slots(&old, &new).expect("single last-attr diff");
        let elapsed = start.elapsed().as_micros();
        assert_eq!(
            ops,
            vec![PatchOp::SetAttr {
                slot: 0,
                name: format!("data-a{}", n - 1),
                value: "new".into(),
                force: false,
            }]
        );
        if n == 800 {
            dur_800 = elapsed.max(1);
        }
        if n == 3_200 {
            dur_3200 = elapsed;
        }
    }
    // O(N) 规模扩大 4 倍后耗时远低于二次方的 16 倍（留出 debug 模式噪声余量）
    assert!(
        dur_3200 <= dur_800 * 10 + 5_000,
        "expected near-linear attribute diff scaling: dur_800={dur_800}us, dur_3200={dur_3200}us"
    );
}
