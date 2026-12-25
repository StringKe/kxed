use super::*;

const REMOTE_IMAGE: &str = r#"
import { element, append, prop, component } from "nsh:rt";
import { mount } from "nsh";
import { Window } from "nsh/desktop";
function Page() {
  const image = element("image");
  prop(image, "src", "https://cdn.example.com/cover.png");
  prop(image, "testID", "remote");
  prop(image, "style", {width: 40, height: 40});
  return image;
}
mount(() => component(Window, {id: "main", get children() { return Page; }}));
"#;

#[tokio::test]
async fn remote_images_render_only_for_granted_hosts() {
    let dir = site(REMOTE_IMAGE);
    let page = html(get(&load(&dir).unwrap(), "/").await).await;
    assert!(
        !page.contains("cdn.example.com"),
        "未授权的主机不出 src：{page}"
    );

    for hosts in [vec!["cdn.example.com"], vec!["*.example.com"], vec!["*"]] {
        let ssr = load(&dir)
            .unwrap()
            .with_network_hosts(hosts.clone())
            .unwrap();
        let page = html(get(&ssr, "/").await).await;
        assert!(
            page.contains(r#"src="https://cdn.example.com/cover.png""#),
            "{hosts:?}: {page}"
        );
    }
    let other = load(&dir)
        .unwrap()
        .with_network_hosts(["img.example.org"])
        .unwrap();
    assert!(
        !html(get(&other, "/").await)
            .await
            .contains("cdn.example.com")
    );
}

#[tokio::test]
async fn only_the_app_noscript_and_head_fragment_reach_the_rendered_page() {
    let plain = html(get(&load(&site(APP)).unwrap(), "/").await).await;
    assert!(
        !plain.contains("<noscript"),
        "模板自带的 noscript 不进直出页：{plain}"
    );

    let index = INDEX
        .replace(
            "</head>",
            r#"<link rel="stylesheet" href="/own.css"><style>.own{opacity:1}</style></head>"#,
        )
        .replace(
            "<noscript>JS</noscript>",
            "<noscript data-kx-nsh-keep><style>.own{opacity:1}</style></noscript>",
        );
    let page = html(get(&load(&site_with(APP, &index)).unwrap(), "/").await).await;
    assert!(
        page.contains(r#"<link rel="stylesheet" href="/own.css">"#),
        "{page}"
    );
    let (_, after_app) = page.split_once(r#"<div id="app">"#).unwrap();
    assert!(
        after_app.contains("<noscript data-kx-nsh-keep><style>.own{opacity:1}</style></noscript>"),
        "{page}"
    );
}

#[tokio::test]
async fn unrendered_routes_return_the_template_without_a_permit_or_the_loader() {
    let dir = site(APP);
    let ssr = load(&dir)
        .unwrap()
        .with_unrendered_routes(["/private", "/me/"])
        .unwrap()
        .with_limits(1, Duration::from_secs(2))
        .unwrap();
    let busy = ssr.permits.acquire().await.unwrap();
    for path in ["/private", "/me", "/me/settings"] {
        let response = get(&ssr, path).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "no-cache",
            "{path}"
        );
        let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains(r#"<div id="app"></div>"#), "{path}: {body}");
        assert!(!body.contains("data-nsh-ssr"), "{path}");
    }
    assert_eq!(
        get(&ssr, "/members").await.status(),
        503,
        "段边界外照常渲染"
    );
    drop(busy);
    assert_eq!(get(&ssr, "/privately").await.status(), 200);

    for bad in ["me", "/", "//", "/me?x", "/me/*", "/../me"] {
        assert!(
            load(&dir).unwrap().with_unrendered_routes([bad]).is_err(),
            "{bad}"
        );
    }
}

/// `network.hosts` 只放行直出的图片地址：服务端没有 HTTP 栈，放行任意主机也连不出去。
#[tokio::test]
async fn granted_hosts_do_not_open_outbound_connections() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let source = REMOTE_IMAGE
        .replace(
            r#"import { mount } from "nsh";"#,
            r#"import { host, mount } from "nsh";"#,
        )
        .replace(
            "function Page() {",
            &format!(
                "fetch('http://127.0.0.1:{port}/probe').then(() => host.post('kx:head', {{title: 'fetched'}}), e => host.post('kx:head', {{title: 'refused'}}));\nfunction Page() {{"
            ),
        );
    let dir = site(&source);
    let ssr = load(&dir).unwrap().with_network_hosts(["*"]).unwrap();
    let page = html(get(&ssr, "/").await).await;
    assert!(page.contains("<title>refused</title>"), "{page}");
    let pending = listener.into_std().unwrap().accept();
    assert_eq!(
        pending.map(|_| ()).unwrap_err().kind(),
        io::ErrorKind::WouldBlock,
        "服务端渲染不能发出请求"
    );
}

#[test]
fn network_hosts_reject_invalid_patterns() {
    let dir = site(REMOTE_IMAGE);
    for bad in ["", "https://cdn.example.com", "cdn.*.com", "a b"] {
        assert!(
            load(&dir).unwrap().with_network_hosts([bad]).is_err(),
            "{bad}"
        );
    }
}
