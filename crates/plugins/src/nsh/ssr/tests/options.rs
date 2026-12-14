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
    assert!(!html(get(&other, "/").await)
        .await
        .contains("cdn.example.com"));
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
