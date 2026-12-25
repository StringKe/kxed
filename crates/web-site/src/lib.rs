//! `kxed` 独立站群与前端 Web 层：HTML `<head>` / SEO / PWA / Sitemap / 多站点策略 / 静态资源清单 / 弱 ETag。

pub mod asset_manifest;
pub mod etag;
pub use kxed_utils::head;
pub mod pwa;
pub mod seo;
pub mod site;
pub mod sitemap;

pub use asset_manifest::AssetManifest;
pub use etag::{Etagged, IfNoneMatch, attach_weak_etag};
pub use kxed_utils::head::{
    ArticleJsonLd, HeadAlternate, HeadPreload, HeadTag, HeadTagError, OpenGraph, PageHead,
    SoftwareJsonLd, TwitterCard, escape_json_ld_raw, serialize_json_ld,
};
pub use site::{
    AppCtxSite, HostCaptures, SiteAuthPolicy, SiteCsrfPolicy, SiteLocalePolicy, SitePolicy,
    SiteSameSite, SiteSecurityPolicy, SiteSessionCookieOverride, SiteSessionPolicy,
    SiteTemplatePolicy,
};
