//! kxed 官方示例的品牌物料：文件在构建时从 `docs/brand/` 嵌入，路由、`<head>` 标签与导航 logo 取同一份，换品牌只改 `docs/brand/`。

use kxed::axum::http::header;
use kxed::axum::response::{IntoResponse, Response};
use kxed::http::Router;
use kxed::plugins::livecell::elements::{HtmlImg, HtmlSpan, ToHtml};
use kxed::plugins::livecell::{HeadTag, Html};
use kxed::prelude::*;
use std::collections::BTreeMap;

const SVG: &str = "image/svg+xml; charset=utf-8";
const PNG: &str = "image/png";

/// 路径、类型与内容。图标与 Manifest 引用的路径必须逐一出现在这里。
const FILES: [(&str, &str, &[u8]); 9] = [
    (
        "/favicon.ico",
        "image/x-icon",
        include_bytes!("../../../docs/brand/favicon.ico"),
    ),
    (
        "/favicon.svg",
        SVG,
        include_bytes!("../../../docs/brand/favicon.svg"),
    ),
    (
        "/apple-touch-icon.png",
        PNG,
        include_bytes!("../../../docs/brand/apple-touch-icon.png"),
    ),
    (
        "/site.webmanifest",
        "application/manifest+json; charset=utf-8",
        include_bytes!("../../../docs/brand/site.webmanifest"),
    ),
    (
        "/icon-192.png",
        PNG,
        include_bytes!("../../../docs/brand/icon-192.png"),
    ),
    (
        "/icon-512.png",
        PNG,
        include_bytes!("../../../docs/brand/icon-512.png"),
    ),
    (
        "/icon-maskable-512.png",
        PNG,
        include_bytes!("../../../docs/brand/icon-maskable-512.png"),
    ),
    (
        "/og-image.png",
        PNG,
        include_bytes!("../../../docs/brand/og-image.png"),
    ),
    (
        LOGO_MARK,
        SVG,
        include_bytes!("../../../docs/brand/logo-mark.svg"),
    ),
];

/// 导航品牌位的 logo，明暗主题共用同一张。
pub const LOGO_MARK: &str = "/logo-mark.svg";

/// 账户页顶栏与登录页面板上的品牌位：与导航品牌位同一张 logo 加店铺名。
pub fn account_brand() -> Html {
    Html::fragment([
        HtmlImg::new()
            .class("kxed-account-brand-logo")
            .src(LOGO_MARK)
            .alt("")
            .to_html(),
        HtmlSpan::new().child(Html::text(SHOP_NAME)).to_html(),
    ])
}

/// 店铺名是虚构的商家，不是 kxed；logo 属于 kxed 官方示例。
pub const SHOP_NAME: &str = "星河数码";

pub fn head_tags(head: &mut Vec<HeadTag>) {
    let tag = |attributes: [(&str, &str); 2]| {
        attributes
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect::<BTreeMap<_, _>>()
    };
    head.extend([
        HeadTag::Link(BTreeMap::from([
            ("href".to_owned(), "/favicon.svg".to_owned()),
            ("rel".to_owned(), "icon".to_owned()),
            ("type".to_owned(), "image/svg+xml".to_owned()),
        ])),
        HeadTag::Link(BTreeMap::from([
            ("href".to_owned(), "/favicon.ico".to_owned()),
            ("rel".to_owned(), "icon".to_owned()),
            ("sizes".to_owned(), "48x48".to_owned()),
        ])),
        HeadTag::link("apple-touch-icon", "/apple-touch-icon.png"),
        HeadTag::link("manifest", "/site.webmanifest"),
        HeadTag::meta_name("theme-color", "#1971c2"),
        HeadTag::Meta(tag([
            ("property", "og:image"),
            ("content", "/og-image.png"),
        ])),
    ]);
}

pub fn routes(router: &mut Router) {
    for (path, content_type, body) in FILES {
        router.route(path, get(move || asset(content_type, body)));
    }
}

async fn asset(content_type: &'static str, body: &'static [u8]) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        body,
    )
        .into_response()
}
