use crate::proptest_support::run_cases;
use crate::session::sso_url::{
    canonical_host, expand_next_with_request_host, extract_request_host, host_allowed,
    resolve_sso_login_url, validate_redirect_next,
};
use kxed_core::RequestScheme;
use kxed_core::http::header::HOST;
use kxed_core::http::{HeaderMap, HeaderValue};
use std::net::Ipv6Addr;

fn format_ipv6_variants(addr: Ipv6Addr) -> Vec<String> {
    let segs = addr.segments();
    let full_lower = format!(
        "{:04x}:{:04x}:{:04x}:{:04x}:{:04x}:{:04x}:{:04x}:{:04x}",
        segs[0], segs[1], segs[2], segs[3], segs[4], segs[5], segs[6], segs[7]
    );
    let full_upper = full_lower.to_ascii_uppercase();
    let unpadded = format!(
        "{:x}:{:x}:{:x}:{:x}:{:x}:{:x}:{:x}:{:x}",
        segs[0], segs[1], segs[2], segs[3], segs[4], segs[5], segs[6], segs[7]
    );
    let compact = addr.to_string();
    vec![
        compact.clone(),
        format!("[{compact}]"),
        full_lower.clone(),
        format!("[{full_lower}]"),
        full_upper.clone(),
        format!("[{full_upper}]"),
        unpadded,
    ]
}

#[test]
fn proptest_validate_redirect_next_blocks_open_redirect_and_excluded_loops() {
    let excluded = ["/account/login", "/account/logout", "/auth"];
    run_cases(128, 0x5501_f100, |rng, seed| {
        let domain = format!("{}.example.com", rng.ident(3, 8));
        let evil = format!("{}.evil.test", rng.ident(3, 8));
        let allowed = vec![domain.clone()];
        let sub = rng.ident(2, 8);
        let scheme = if rng.bool() { "https" } else { "http" };

        // 合法站内路径与白名单绝对地址放行。
        let ok_rel = format!("/{sub}/dashboard?tab=1");
        assert_eq!(
            validate_redirect_next(&ok_rel, &allowed, &excluded, true).as_deref(),
            Some(ok_rel.as_str()),
            "seed={seed}"
        );
        let ok_abs = format!("{scheme}://{domain}/{sub}/dashboard?tab=1");
        assert_eq!(
            validate_redirect_next(&ok_abs, &allowed, &excluded, true).as_deref(),
            Some(ok_abs.as_str()),
            "seed={seed}"
        );

        // 开放重定向：未授权域、userinfo 伪装、协议相对、非 http 协议、点段遍历一律拒绝。
        for bad in [
            format!("{scheme}://{evil}/{sub}"),
            format!("{scheme}://{domain}@{evil}/{sub}"),
            format!("//{evil}/{sub}"),
            format!("javascript:alert({sub})"),
            format!("ftp://{domain}/{sub}"),
            format!("{scheme}://{domain}/{sub}/../secret"),
            format!("{scheme}://{domain}/{sub}\\evil"),
            format!("/{sub}\r\nSet-Cookie: a=1"),
        ] {
            assert_eq!(
                validate_redirect_next(&bad, &allowed, &excluded, true),
                None,
                "seed={seed} bad={bad}"
            );
        }

        // 防登录跳转死循环：相对路径与绝对 URL 命中 excluded_routes 均拒绝。
        let prefix = *rng.choose(&excluded);
        for loop_target in [
            prefix.to_owned(),
            format!("{prefix}/{sub}"),
            format!("{prefix}?next=/{sub}"),
            format!("{scheme}://{domain}{prefix}"),
            format!("{scheme}://{domain}{prefix}/{sub}?next=/{sub}"),
        ] {
            assert_eq!(
                validate_redirect_next(&loop_target, &allowed, &excluded, true),
                None,
                "seed={seed} loop_target={loop_target}"
            );
            assert_eq!(
                validate_redirect_next(&loop_target, &allowed, &excluded, false),
                None,
                "seed={seed} non-strict loop_target={loop_target}"
            );
        }

        // 前缀相似但非路径段边界的路由不误杀。
        let sibling = format!("{scheme}://{domain}{prefix}2/{sub}");
        assert_eq!(
            validate_redirect_next(&sibling, &allowed, &excluded, true).as_deref(),
            Some(sibling.as_str()),
            "seed={seed}"
        );
    });
}

#[test]
fn proptest_ipv6_equivalence_in_host_allowed_and_canonical_host() {
    run_cases(128, 0x1006_aadd, |rng, seed| {
        let mut segs = [0u16; 8];
        for seg in &mut segs {
            *seg = if rng.usize(3) == 0 {
                0
            } else {
                (rng.next_u64() & 0xffff) as u16
            };
        }
        let addr = Ipv6Addr::from(segs);
        let variants = format_ipv6_variants(addr);
        let expected = addr.to_string();
        for variant in &variants {
            assert_eq!(
                canonical_host(variant),
                expected,
                "seed={seed} variant={variant}"
            );
        }
        let a = rng.choose(&variants);
        let b = rng.choose(&variants);
        assert!(
            host_allowed(a, std::slice::from_ref(b)),
            "seed={seed} a={a} b={b} must be equivalent"
        );

        let mut other_segs = segs;
        other_segs[7] = other_segs[7].wrapping_add(1);
        let other = Ipv6Addr::from(other_segs);
        assert!(
            !host_allowed(a, &[other.to_string()]),
            "seed={seed} distinct IPv6 must not match"
        );
    });
}

#[test]
fn duplicate_host_headers_are_rejected_and_untrusted_forwarded_proto_is_ignored() {
    let mut dup = HeaderMap::new();
    dup.append(HOST, HeaderValue::from_static("allowed.example.com"));
    dup.append(HOST, HeaderValue::from_static("evil.example.com"));
    assert_eq!(extract_request_host(&dup), None);
    assert_eq!(
        resolve_sso_login_url(
            "{scheme}://{host}/login",
            &["allowed.example.com".to_owned()],
            &dup,
            Some(RequestScheme::Https),
            true,
        ),
        None
    );
    assert_eq!(
        expand_next_with_request_host(
            "/dashboard",
            "https://sso.example.com/login",
            &["allowed.example.com".to_owned()],
            &dup,
            Some(RequestScheme::Https),
            true,
        ),
        "/dashboard"
    );

    // authoritative_scheme == None 时绝不盲信 x-forwarded-proto。
    let mut spoofed = HeaderMap::new();
    spoofed.insert(HOST, HeaderValue::from_static("app.example.com:8080"));
    spoofed.insert("x-forwarded-proto", HeaderValue::from_static("https"));
    assert_eq!(
        resolve_sso_login_url(
            "{scheme}://{host}:18000/account/login",
            &["app.example.com".to_owned()],
            &spoofed,
            None,
            true,
        )
        .as_deref(),
        Some("http://app.example.com:18000/account/login")
    );
    assert_eq!(
        expand_next_with_request_host(
            "/dashboard",
            "http://sso.example.com/login",
            &["app.example.com".to_owned()],
            &spoofed,
            None,
            true,
        ),
        "http://app.example.com:8080/dashboard"
    );
}
