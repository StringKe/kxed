use std::fmt;

/// Sitemap 条目更新频率提示。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeFreq {
    Always,
    Hourly,
    Daily,
    Weekly,
    Monthly,
    Yearly,
    Never,
}

impl ChangeFreq {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::Hourly => "hourly",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
            Self::Yearly => "yearly",
            Self::Never => "never",
        }
    }
}

/// 单条 `xhtml:link rel="alternate" hreflang="..."` 多语言替代地址。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SitemapAlternate {
    pub hreflang: String,
    pub href: String,
}

impl SitemapAlternate {
    pub fn new(hreflang: impl Into<String>, href: impl Into<String>) -> Self {
        Self {
            hreflang: hreflang.into(),
            href: href.into(),
        }
    }
}

/// 单条 Google Image Sitemap `<image:image>` 子条目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SitemapImage {
    pub loc: String,
    pub title: Option<String>,
    pub caption: Option<String>,
    pub geo_location: Option<String>,
    pub license: Option<String>,
}

impl SitemapImage {
    pub fn new(loc: impl Into<String>) -> Self {
        Self {
            loc: loc.into(),
            title: None,
            caption: None,
            geo_location: None,
            license: None,
        }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn caption(mut self, caption: impl Into<String>) -> Self {
        self.caption = Some(caption.into());
        self
    }

    pub fn geo_location(mut self, geo_location: impl Into<String>) -> Self {
        self.geo_location = Some(geo_location.into());
        self
    }

    pub fn license(mut self, license: impl Into<String>) -> Self {
        self.license = Some(license.into());
        self
    }
}

/// 单条 Sitemap `<url>` 条目。
#[derive(Clone, Debug, PartialEq)]
pub struct SitemapUrl {
    pub loc: String,
    pub lastmod: Option<String>,
    pub changefreq: Option<ChangeFreq>,
    pub priority: Option<f32>,
    pub alternates: Vec<SitemapAlternate>,
    pub images: Vec<SitemapImage>,
}

impl SitemapUrl {
    pub fn new(loc: impl Into<String>) -> Self {
        Self {
            loc: loc.into(),
            lastmod: None,
            changefreq: None,
            priority: None,
            alternates: Vec::new(),
            images: Vec::new(),
        }
    }

    pub fn lastmod(mut self, lastmod: impl Into<String>) -> Self {
        self.lastmod = Some(lastmod.into());
        self
    }

    pub fn changefreq(mut self, freq: ChangeFreq) -> Self {
        self.changefreq = Some(freq);
        self
    }

    pub fn priority(mut self, priority: f32) -> Self {
        self.priority = Some(priority);
        self
    }

    pub fn alternate(mut self, hreflang: impl Into<String>, href: impl Into<String>) -> Self {
        self.alternates.push(SitemapAlternate::new(hreflang, href));
        self
    }

    pub fn alternates(mut self, alternates: impl IntoIterator<Item = SitemapAlternate>) -> Self {
        self.alternates.extend(alternates);
        self
    }

    pub fn image(mut self, image: SitemapImage) -> Self {
        self.images.push(image);
        self
    }

    pub fn images(mut self, images: impl IntoIterator<Item = SitemapImage>) -> Self {
        self.images.extend(images);
        self
    }
}

/// Sitemap 构建与分片校验失败类型。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SitemapError {
    EmptyLoc,
    InvalidUrl(String),
    InvalidPriority,
    ChunkLimitExceeded,
}

impl fmt::Display for SitemapError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyLoc => formatter.write_str("sitemap url loc must not be empty"),
            Self::InvalidUrl(url) => write!(formatter, "invalid sitemap url: {url}"),
            Self::InvalidPriority => {
                formatter.write_str("sitemap priority must be within 0.0..=1.0")
            }
            Self::ChunkLimitExceeded => {
                formatter.write_str("sitemap entry exceeds configured chunk limits")
            }
        }
    }
}

impl std::error::Error for SitemapError {}
