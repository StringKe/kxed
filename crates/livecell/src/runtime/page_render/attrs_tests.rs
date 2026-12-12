use super::attrs::parse_open_tag;
use super::auto_diff::{count_auto_slots, diff_auto_slots};
use crate::PatchOp;
use std::time::Instant;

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
