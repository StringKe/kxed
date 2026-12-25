use crate::etag::attach_weak_etag;
use crate::pwa::types::{
    ManifestIcon, ManifestRelatedApplication, ManifestScreenshot, ManifestShortcut,
};
use kxed_core::AppErr;
use kxed_core::http::HeaderValue;
use kxed_core::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use kxed_core::http::response::{IntoResponse, Response};
use serde::Serialize;

const MANIFEST_CONTENT_TYPE: HeaderValue =
    HeaderValue::from_static("application/manifest+json; charset=utf-8");
const NO_CACHE: HeaderValue = HeaderValue::from_static("no-cache");

/// W3C Web App Manifest 构建器；实现 [`IntoResponse`] 返回 `application/manifest+json; charset=utf-8`、`Cache-Control: no-cache` 与弱 `ETag`。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct WebManifest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub short_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orientation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub icons: Vec<ManifestIcon>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shortcuts: Vec<ManifestShortcut>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub screenshots: Vec<ManifestScreenshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefer_related_applications: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub related_applications: Vec<ManifestRelatedApplication>,
}

impl WebManifest {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    #[must_use]
    pub fn short_name(mut self, short_name: impl Into<String>) -> Self {
        self.short_name = Some(short_name.into());
        self
    }

    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    #[must_use]
    pub fn start_url(mut self, start_url: impl Into<String>) -> Self {
        self.start_url = Some(start_url.into());
        self
    }

    #[must_use]
    pub fn display(mut self, display: impl Into<String>) -> Self {
        self.display = Some(display.into());
        self
    }

    #[must_use]
    pub fn orientation(mut self, orientation: impl Into<String>) -> Self {
        self.orientation = Some(orientation.into());
        self
    }

    #[must_use]
    pub fn background_color(mut self, background_color: impl Into<String>) -> Self {
        self.background_color = Some(background_color.into());
        self
    }

    #[must_use]
    pub fn theme_color(mut self, theme_color: impl Into<String>) -> Self {
        self.theme_color = Some(theme_color.into());
        self
    }

    #[must_use]
    pub fn lang(mut self, lang: impl Into<String>) -> Self {
        self.lang = Some(lang.into());
        self
    }

    #[must_use]
    pub fn dir(mut self, dir: impl Into<String>) -> Self {
        self.dir = Some(dir.into());
        self
    }

    #[must_use]
    pub fn scope(mut self, scope: impl Into<String>) -> Self {
        self.scope = Some(scope.into());
        self
    }

    #[must_use]
    pub fn category(mut self, category: impl Into<String>) -> Self {
        self.categories.push(category.into());
        self
    }

    #[must_use]
    pub fn categories(mut self, categories: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.categories
            .extend(categories.into_iter().map(Into::into));
        self
    }

    #[must_use]
    pub fn icon(mut self, icon: ManifestIcon) -> Self {
        self.icons.push(icon);
        self
    }

    #[must_use]
    pub fn icons(mut self, icons: impl IntoIterator<Item = ManifestIcon>) -> Self {
        self.icons.extend(icons);
        self
    }

    #[must_use]
    pub fn shortcut(mut self, shortcut: ManifestShortcut) -> Self {
        self.shortcuts.push(shortcut);
        self
    }

    #[must_use]
    pub fn shortcuts(mut self, shortcuts: impl IntoIterator<Item = ManifestShortcut>) -> Self {
        self.shortcuts.extend(shortcuts);
        self
    }

    #[must_use]
    pub fn screenshot(mut self, screenshot: ManifestScreenshot) -> Self {
        self.screenshots.push(screenshot);
        self
    }

    #[must_use]
    pub fn screenshots(
        mut self,
        screenshots: impl IntoIterator<Item = ManifestScreenshot>,
    ) -> Self {
        self.screenshots.extend(screenshots);
        self
    }

    #[must_use]
    pub fn prefer_related_applications(mut self, prefer: bool) -> Self {
        self.prefer_related_applications = Some(prefer);
        self
    }

    #[must_use]
    pub fn related_application(mut self, app: ManifestRelatedApplication) -> Self {
        self.related_applications.push(app);
        self
    }

    #[must_use]
    pub fn related_applications(
        mut self,
        apps: impl IntoIterator<Item = ManifestRelatedApplication>,
    ) -> Self {
        self.related_applications.extend(apps);
        self
    }
}

impl IntoResponse for WebManifest {
    fn into_response(self) -> Response {
        let body = match serde_json::to_vec(&self) {
            Ok(body) => body,
            Err(error) => {
                return AppErr::wiring(format_args!(
                    "WebManifest could not be serialized: {error}"
                ))
                .with_code("encode_failed")
                .into_response();
            }
        };
        let mut response = (
            [
                (CONTENT_TYPE, MANIFEST_CONTENT_TYPE),
                (CACHE_CONTROL, NO_CACHE),
            ],
            body.clone(),
        )
            .into_response();
        attach_weak_etag(&mut response, &body);
        response
    }
}
