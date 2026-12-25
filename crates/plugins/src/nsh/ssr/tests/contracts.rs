use super::*;
use crate::proptest_support::Rng;

#[test]
fn only_success_not_found_and_gone_can_be_page_statuses() {
    for code in 100..=999 {
        let status = StatusCode::from_u16(code).unwrap();
        let page = std::panic::catch_unwind(|| NshPage::new("page", json!({})).status(status));
        let expected = matches!(code, 200..=299 | 404 | 410).then_some(status);
        assert_eq!(page.ok().map(|page| page.status), expected, "{code}");
    }
}

#[tokio::test]
async fn only_complete_nonempty_route_segments_bypass_the_render_budget() {
    let dir = site(APP);
    let ssr = load(&dir)
        .unwrap()
        .with_limits(1, kxed_core::testing::EVENT_LIMIT)
        .unwrap();
    let _busy = ssr.permits.acquire().await.unwrap();
    let mut rng = Rng::new(0x09b7_5e27);
    for depth in 1..=4 {
        let mut prefix = String::new();
        for _ in 0..depth {
            prefix.push('/');
            prefix.push_str(&rng.ident(1, 16));
        }
        for trailing in 0..=4 {
            let suffix = "/".repeat(trailing);
            let route = format!("{prefix}{suffix}");
            assert!(
                ssr.clone()
                    .with_unrendered_routes([route.clone(), format!("/{suffix}")])
                    .is_err()
            );
            let configured = ssr.clone().with_unrendered_routes([route]).unwrap();
            for path in [prefix.clone(), format!("{prefix}/child?ref=1")] {
                let response = get(&configured, &path).await;
                assert_eq!(response.status(), StatusCode::OK, "{path}");
                assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
            }
            for path in ["/".to_owned(), format!("{prefix}x"), format!("/x{prefix}")] {
                assert_eq!(
                    get(&configured, &path).await.status(),
                    StatusCode::SERVICE_UNAVAILABLE,
                    "{path}"
                );
            }
        }
    }
}

#[tokio::test]
async fn only_relative_content_hashes_control_static_caching() {
    let dir = tempfile::tempdir().unwrap();
    let mut rng = Rng::new(0x2608_8c13);
    for len in 8..=12 {
        let hash = &format!("{:016x}", rng.next_u64())[..len];
        for (token, hashed) in [(hash.to_owned(), len >= 10), (format!("{hash}z"), false)] {
            for deployment in ["site", "release.20261214093000"] {
                let root = dir.path().join(deployment);
                let router = web::router(&NshWebConfig::static_dir("/app", &root));
                for relative in [format!("app.{token}.js"), format!("browser.{token}/dom.js")] {
                    let file = root.join(&relative);
                    fs::create_dir_all(file.parent().unwrap()).unwrap();
                    fs::write(&file, b"asset").unwrap();
                    let request = Request::get(format!("/app/{relative}"))
                        .body(Body::empty())
                        .unwrap();
                    let response = router.clone().oneshot(request).await.unwrap();
                    assert_eq!(response.status(), StatusCode::OK);
                    let expected = if hashed {
                        "public, max-age=31536000, immutable"
                    } else {
                        "no-cache"
                    };
                    assert_eq!(
                        response.headers()[header::CACHE_CONTROL],
                        expected,
                        "{deployment}/{relative}"
                    );
                }
            }
        }
    }
}
