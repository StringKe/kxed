//! 站点品牌物料：取自 `docs/brand/` 的标志、HTML `<head>` 元信息，以及编译期嵌入的 Favicon、PWA 与文档配图路由。
//! 所有物料编进单一 binary，同源响应满足 Livecell 的 `img-src 'self' data:` 策略，无需额外镜像复制步骤。

use kxed::axum::extract::Path;
use kxed::axum::http::{header, StatusCode};
use kxed::axum::response::{IntoResponse, Response};
use kxed::http::Router;
use kxed::plugins::livecell::elements::{HtmlImg, ToHtml};
use kxed::plugins::livecell::sdui::Html;
use kxed::plugins::livecell::HeadTag;
use kxed::prelude::*;
use std::collections::BTreeMap;

/// 横版标志：浅色与深色各一张，随站点配色切换（`site.css` 的 `site-logo-*`）；`class` 决定它在哪里出现与多大。
pub fn logo(class: &str) -> Html {
    let image = |theme: &str| {
        HtmlImg::new()
            .class(format!("{class} site-logo-{theme}"))
            .src(format!("/brand/logo-horizontal-{theme}.svg"))
            .alt("kxed")
            .width(228)
            .height(64)
            .to_html()
    };
    Html::fragment([image("light"), image("dark")])
}

const CACHE_DAY: &str = "public, max-age=86400";
const SVG: &str = "image/svg+xml; charset=utf-8";
const PNG: &str = "image/png";
const ICO: &str = "image/x-icon";
const MANIFEST: &str = "application/manifest+json; charset=utf-8";

const FAVICON_ICO: &[u8] = include_bytes!("../../../docs/brand/favicon.ico");
const FAVICON_SVG: &[u8] = include_bytes!("../../../docs/brand/favicon.svg");
const APPLE_TOUCH_ICON: &[u8] = include_bytes!("../../../docs/brand/apple-touch-icon.png");
const ICON_192: &[u8] = include_bytes!("../../../docs/brand/icon-192.png");
const ICON_512: &[u8] = include_bytes!("../../../docs/brand/icon-512.png");
const ICON_MASKABLE_512: &[u8] = include_bytes!("../../../docs/brand/icon-maskable-512.png");
const OG_IMAGE: &[u8] = include_bytes!("../../../docs/brand/og-image.png");
const WEB_MANIFEST: &[u8] = include_bytes!("../../../docs/brand/site.webmanifest");
const JPEG: &str = "image/jpeg";
/// 文件名带内容哈希的资源：换了内容地址就变，可以让浏览器与 CDN 永久缓存。
const CACHE_IMMUTABLE: &str = "public, max-age=31536000, immutable";

// 首页「界面」特性的截图（full-admin 分析页，浅色与深色）：`SCREEN_LIGHT`、`SCREEN_DARK` 是带哈希的地址。
include!(concat!(env!("OUT_DIR"), "/screens.rs"));

const BRAND_FILES: &[(&str, &str, &[u8])] = &[
    ("favicon.ico", ICO, FAVICON_ICO),
    ("favicon.svg", SVG, FAVICON_SVG),
    ("apple-touch-icon.png", PNG, APPLE_TOUCH_ICON),
    ("icon-192.png", PNG, ICON_192),
    ("icon-512.png", PNG, ICON_512),
    ("icon-maskable-512.png", PNG, ICON_MASKABLE_512),
    ("og-image.png", PNG, OG_IMAGE),
    ("site.webmanifest", MANIFEST, WEB_MANIFEST),
    (
        "favicon-16x16.png",
        PNG,
        include_bytes!("../../../docs/brand/favicon-16x16.png"),
    ),
    (
        "favicon-32x32.png",
        PNG,
        include_bytes!("../../../docs/brand/favicon-32x32.png"),
    ),
    (
        "logo-mark.svg",
        SVG,
        include_bytes!("../../../docs/brand/logo-mark.svg"),
    ),
    (
        "logo-mark-glyph.svg",
        SVG,
        include_bytes!("../../../docs/brand/logo-mark-glyph.svg"),
    ),
    (
        "logo-mark-glyph-dark.svg",
        SVG,
        include_bytes!("../../../docs/brand/logo-mark-glyph-dark.svg"),
    ),
    (
        "logo-mark-mono.svg",
        SVG,
        include_bytes!("../../../docs/brand/logo-mark-mono.svg"),
    ),
    (
        "logo-horizontal-light.svg",
        SVG,
        include_bytes!("../../../docs/brand/logo-horizontal-light.svg"),
    ),
    (
        "logo-horizontal-dark.svg",
        SVG,
        include_bytes!("../../../docs/brand/logo-horizontal-dark.svg"),
    ),
    (
        "logo-stacked-light.svg",
        SVG,
        include_bytes!("../../../docs/brand/logo-stacked-light.svg"),
    ),
    (
        "logo-stacked-dark.svg",
        SVG,
        include_bytes!("../../../docs/brand/logo-stacked-dark.svg"),
    ),
    (
        "banner-light.svg",
        SVG,
        include_bytes!("../../../docs/brand/banner-light.svg"),
    ),
    (
        "banner-dark.svg",
        SVG,
        include_bytes!("../../../docs/brand/banner-dark.svg"),
    ),
    (
        "og-image.svg",
        SVG,
        include_bytes!("../../../docs/brand/og-image.svg"),
    ),
    (
        "social-preview.svg",
        SVG,
        include_bytes!("../../../docs/brand/social-preview.svg"),
    ),
    (
        "social-preview.png",
        PNG,
        include_bytes!("../../../docs/brand/social-preview.png"),
    ),
];

/// 为全部站点页面写入 Favicon、PWA、主题色与 Open Graph / Twitter 的通用标签（站名、图片、语言）；每页自己的标题、说明与地址见 `meta`。
pub fn head_tags(head: &mut Vec<HeadTag>) {
    head.extend([
        link([
            ("href", "/favicon.svg"),
            ("rel", "icon"),
            ("type", "image/svg+xml"),
        ]),
        link([
            ("href", "/favicon.ico"),
            ("rel", "icon"),
            ("sizes", "48x48"),
        ]),
        link([
            ("href", "/brand/favicon-32x32.png"),
            ("rel", "icon"),
            ("sizes", "32x32"),
            ("type", "image/png"),
        ]),
        link([
            ("href", "/brand/favicon-16x16.png"),
            ("rel", "icon"),
            ("sizes", "16x16"),
            ("type", "image/png"),
        ]),
        HeadTag::link("apple-touch-icon", "/apple-touch-icon.png"),
        HeadTag::link("manifest", "/site.webmanifest"),
        meta([
            ("content", "#1971c2"),
            ("media", "(prefers-color-scheme: light)"),
            ("name", "theme-color"),
        ]),
        meta([
            ("content", "#141414"),
            ("media", "(prefers-color-scheme: dark)"),
            ("name", "theme-color"),
        ]),
        meta([("content", "kxed"), ("property", "og:site_name")]),
        meta([
            ("content", "https://kxed.dev/og-image.png"),
            ("property", "og:image"),
        ]),
        meta([("content", "1200"), ("property", "og:image:width")]),
        meta([("content", "630"), ("property", "og:image:height")]),
        meta([
            (
                "content",
                "kxed 标志与「一份代码，一个 binary，一个或多个进程」",
            ),
            ("property", "og:image:alt"),
        ]),
        meta([("content", "zh_CN"), ("property", "og:locale")]),
        HeadTag::meta_name("twitter:card", "summary_large_image"),
        HeadTag::meta_name("twitter:image", "https://kxed.dev/og-image.png"),
        HeadTag::meta_name(
            "twitter:image:alt",
            "kxed 标志与「一份代码，一个 binary，一个或多个进程」",
        ),
    ]);
}

/// 挂载站点根路径图标、Web Manifest、OG 卡片、首页截图（`/screens/{带哈希的文件名}`）与 `/brand/{file}`、`/docs/brand/{file}` 物料路由。
pub fn routes(router: &mut Router) {
    router
        .route("/favicon.ico", get(|| static_asset(ICO, FAVICON_ICO)))
        .route("/favicon.svg", get(|| static_asset(SVG, FAVICON_SVG)))
        .route(
            "/apple-touch-icon.png",
            get(|| static_asset(PNG, APPLE_TOUCH_ICON)),
        )
        .route("/icon-192.png", get(|| static_asset(PNG, ICON_192)))
        .route("/icon-512.png", get(|| static_asset(PNG, ICON_512)))
        .route(
            "/icon-maskable-512.png",
            get(|| static_asset(PNG, ICON_MASKABLE_512)),
        )
        .route("/og-image.png", get(|| static_asset(PNG, OG_IMAGE)))
        .route(
            "/site.webmanifest",
            get(|| static_asset(MANIFEST, WEB_MANIFEST)),
        )
        .route("/brand/{file}", get(brand_file))
        .route("/docs/brand/{file}", get(brand_file))
        .route("/screens/{file}", get(screen_file));
}

async fn screen_file(Path(file): Path<String>) -> Response {
    match SCREEN_FILES.iter().find(|(name, _)| *name == file) {
        Some((_, body)) => (
            [
                (header::CONTENT_TYPE, JPEG),
                (header::CACHE_CONTROL, CACHE_IMMUTABLE),
            ],
            *body,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn static_asset(content_type: &'static str, body: &'static [u8]) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, CACHE_DAY),
        ],
        body,
    )
        .into_response()
}

async fn brand_file(Path(file): Path<String>) -> Response {
    match BRAND_FILES.iter().find(|(name, _, _)| *name == file) {
        Some((_, content_type, body)) => static_asset(content_type, body).await,
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(crate) fn link<const N: usize>(entries: [(&str, &str); N]) -> HeadTag {
    HeadTag::Link(BTreeMap::from(
        entries.map(|(k, v)| (k.to_owned(), v.to_owned())),
    ))
}

pub(crate) fn meta<const N: usize>(entries: [(&str, &str); N]) -> HeadTag {
    HeadTag::Meta(BTreeMap::from(
        entries.map(|(k, v)| (k.to_owned(), v.to_owned())),
    ))
}

#[cfg(test)]
mod tests {
    use super::{head_tags, logo, BRAND_FILES, SCREEN_DARK, SCREEN_FILES, SCREEN_LIGHT};

    #[test]
    fn screen_addresses_carry_a_content_hash_and_are_served() {
        for address in [SCREEN_LIGHT, SCREEN_DARK] {
            let file = address.strip_prefix("/screens/").expect("screen route");
            let hash = file.split('.').nth(1).expect("hash segment");
            assert_eq!(hash.len(), 16, "{file}");
            assert!(hash.chars().all(|c| c.is_ascii_hexdigit()), "{file}");
            assert!(
                SCREEN_FILES
                    .iter()
                    .any(|(name, body)| *name == file && !body.is_empty()),
                "{file}"
            );
        }
        assert_ne!(SCREEN_LIGHT, SCREEN_DARK);
    }

    #[test]
    fn head_tags_emit_favicons_manifest_and_open_graph() {
        let mut tags = Vec::new();
        head_tags(&mut tags);
        let rendered: String = tags
            .iter()
            .map(|tag| tag.to_html().expect("valid head tag"))
            .collect();
        assert!(rendered.contains("href=\"/favicon.svg\""), "{rendered}");
        assert!(rendered.contains("href=\"/favicon.ico\""), "{rendered}");
        assert!(
            rendered.contains("href=\"/apple-touch-icon.png\""),
            "{rendered}"
        );
        assert!(
            rendered.contains("href=\"/site.webmanifest\""),
            "{rendered}"
        );
        assert!(rendered.contains("property=\"og:image\""), "{rendered}");
        assert!(
            rendered.contains("https://kxed.dev/og-image.png"),
            "{rendered}"
        );
    }

    #[test]
    fn the_logo_comes_from_the_brand_directory_in_both_themes() {
        let html = logo("x").into_string();
        assert!(html.contains("/brand/logo-horizontal-light.svg"), "{html}");
        assert!(html.contains("/brand/logo-horizontal-dark.svg"), "{html}");
        for file in ["logo-horizontal-light.svg", "logo-horizontal-dark.svg"] {
            assert!(
                BRAND_FILES
                    .iter()
                    .any(|(name, _, body)| *name == file && !body.is_empty()),
                "{file} must be served"
            );
        }
    }
}
