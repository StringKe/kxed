//! 属性测试：覆盖 `<head>` 注入中 JSON-LD、内联 JS 与内联 CSS 的 raw-text 逃逸防护（对应 fix 8a37bf3e6）。

use super::super::HeadTag;
use serde_json::{json, Value};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn choose<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[(self.next() as usize) % items.len()]
    }

    fn adversarial_string(&mut self, max_parts: usize) -> String {
        const PARTS: &[&str] = &[
            "</script>",
            "</SCRIPT>",
            "</ScRiPt ",
            "</style>",
            "</STYLE>",
            "<!--",
            "-->",
            "<",
            ">",
            "&",
            "\"",
            "'",
            "\\",
            "\u{2028}",
            "\u{2029}",
            "hello",
            "中文",
            "a<b&&c>d",
        ];
        let count = 1 + ((self.next() as usize) % max_parts.max(1));
        let mut out = String::new();
        for _ in 0..count {
            out.push_str(self.choose(PARTS));
        }
        out
    }
}

#[test]
fn json_ld_escapes_all_dangerous_chars_and_round_trips_json_value() {
    for case in 0..256u64 {
        let seed = 0x8a37_bf3e_u64.wrapping_add(case.wrapping_mul(0x9e37_79b9));
        let mut rng = Rng(seed);
        let value = json!({
            "@context": "https://schema.org",
            "name": rng.adversarial_string(6),
            "description": rng.adversarial_string(8),
            "nested": [rng.adversarial_string(5), rng.adversarial_string(5)],
        });

        let tag = HeadTag::json_ld(&value);
        let mut rendered = String::new();
        tag.write_html(&mut rendered);

        let prefix = "<script type=\"application/ld+json\">";
        let suffix = "</script>";
        assert!(rendered.starts_with(prefix), "seed={seed}");
        assert!(rendered.ends_with(suffix), "seed={seed}");
        let inner = &rendered[prefix.len()..rendered.len() - suffix.len()];

        // JSON-LD 内文不得出现任何裸 `<`、`>`、`&`、U+2028、U+2029，防止提前闭合 script 或破坏 JS 解析。
        assert!(!inner.contains('<'), "seed={seed} raw '<' leaked: {inner}");
        assert!(!inner.contains('>'), "seed={seed} raw '>' leaked: {inner}");
        assert!(!inner.contains('&'), "seed={seed} raw '&' leaked: {inner}");
        assert!(!inner.contains('\u{2028}'), "seed={seed} U+2028 leaked");
        assert!(!inner.contains('\u{2029}'), "seed={seed} U+2029 leaked");

        let parsed: Value = serde_json::from_str(inner)
            .unwrap_or_else(|e| panic!("seed={seed} escaped json-ld invalid: {e}: {inner}"));
        assert_eq!(parsed, value, "seed={seed} json-ld roundtrip mismatch");
    }
}

#[test]
fn inline_script_and_style_never_leak_closing_raw_text_tags() {
    for case in 0..256u64 {
        let seed = 0x5c21_9701_u64.wrapping_add(case.wrapping_mul(0x9e37_79b9));
        let mut rng = Rng(seed);
        let raw = rng.adversarial_string(10);

        let mut js_out = String::new();
        HeadTag::inline_script(raw.clone()).write_html(&mut js_out);
        let js_inner = &js_out["<script>".len()..js_out.len() - "</script>".len()];
        let js_lower = js_inner.to_ascii_lowercase();
        assert!(
            !js_lower.contains("</script"),
            "seed={seed} js_inner={js_inner}"
        );
        assert!(
            !js_lower.contains("<!--"),
            "seed={seed} js_inner={js_inner}"
        );

        let mut css_out = String::new();
        HeadTag::inline_style(raw).write_html(&mut css_out);
        let css_inner = &css_out["<style>".len()..css_out.len() - "</style>".len()];
        let css_lower = css_inner.to_ascii_lowercase();
        assert!(
            !css_lower.contains("</style"),
            "seed={seed} css_inner={css_inner}"
        );
    }
}
