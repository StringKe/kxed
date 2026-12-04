//! 属性测试：覆盖 SPA `Accept` 协商一致性与子串欺骗拒绝不变量（对应 fix 5ea369872）。

use super::spa_match;
use axum::http::header::ACCEPT;
use axum::http::{HeaderMap, HeaderValue};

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
}

#[test]
fn spa_accepts_html_matches_core_negotiation_and_rejects_substring_spoofs() {
    const TYPES: &[&str] = &[
        "text/html",
        "TEXT/HTML",
        "text/html; charset=utf-8",
        "application/json",
        "text/plain",
        "application/xhtml+xml",
        "image/png",
        "text/*",
        "*/*",
    ];
    const QUERIES: &[&str] = &[
        "",
        ";q=0",
        ";q=0.0",
        ";q=0.000",
        ";q=0.5",
        ";q=0.9",
        ";q=1",
        "; q=0",
    ];

    for case in 0..256u64 {
        let seed = 0x5ea3_6987_u64.wrapping_add(case.wrapping_mul(0x9e37_79b9));
        let mut rng = Rng(seed);
        let header_count = 1 + ((rng.next() as usize) % 3);
        let mut headers = HeaderMap::new();
        for _ in 0..header_count {
            let parts_count = 1 + ((rng.next() as usize) % 4);
            let mut parts = Vec::with_capacity(parts_count);
            for _ in 0..parts_count {
                parts.push(format!("{}{}", rng.choose(TYPES), rng.choose(QUERIES)));
            }
            let joined = parts.join(", ");
            headers.append(ACCEPT, HeaderValue::from_str(&joined).unwrap());
        }

        // SPA 的 `accepts_html` 必须与 `kxed_core::accepts_html` 在任意 Accept 组合下完全一致。
        assert_eq!(
            spa_match::accepts_html(&headers),
            kxed_core::accepts_html(&headers),
            "seed={seed} headers={headers:?}"
        );
    }

    // 任意把 `text/html` 塞进子串、扩展媒体类型或参数的欺骗头，均不得被误判为接受 HTML（修复旧版 `.contains("text/html")` 缺陷）。
    const SPOOFS: &[&str] = &[
        "application/json; note=text/html",
        "application/x-text/html",
        "text/html+xml",
        "text/htmlx",
        "x-text/html",
        "text/plain; fallback=text/html",
        "application/octet-stream",
    ];
    for case in 0..128u64 {
        let seed = 0x7e40_0001_u64.wrapping_add(case.wrapping_mul(0x9e37_79b9));
        let mut rng = Rng(seed);
        let count = 1 + ((rng.next() as usize) % 4);
        let items: Vec<&str> = (0..count).map(|_| *rng.choose(SPOOFS)).collect();
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_str(&items.join(", ")).unwrap());
        assert!(
            !spa_match::accepts_html(&headers),
            "seed={seed} spoofed Accept header must not match: {headers:?}"
        );
    }
}
