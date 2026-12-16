use super::DeliveryManifest;

/// Sparkle `appcast-mac.xml` 投影选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SparkleAppcastOptions {
    pub title: String,
    pub base_url: Option<String>,
    pub minimum_system_version: String,
    pub target_keys: Vec<String>,
}

impl Default for SparkleAppcastOptions {
    fn default() -> Self {
        Self {
            title: "Updates".to_owned(),
            base_url: None,
            minimum_system_version: "13.0".to_owned(),
            target_keys: vec![
                "macos-aarch64".to_owned(),
                "darwin-aarch64".to_owned(),
                "macos-x86_64".to_owned(),
                "darwin-x86_64".to_owned(),
                "macos-universal".to_owned(),
            ],
        }
    }
}

impl SparkleAppcastOptions {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = Some(base_url.into());
        self
    }

    #[must_use]
    pub fn with_minimum_system_version(mut self, version: impl Into<String>) -> Self {
        self.minimum_system_version = version.into();
        self
    }

    #[must_use]
    pub fn with_target_keys(mut self, keys: Vec<String>) -> Self {
        self.target_keys = keys;
        self
    }
}

impl DeliveryManifest {
    /// 将 macOS 原生底座资产投影为 Sparkle 2 兼容的 `appcast-mac.xml`；无匹配 macOS 资产时返回 `None`。
    pub fn to_sparkle_appcast_xml(&self, options: &SparkleAppcastOptions) -> Option<String> {
        let mut items = Vec::new();
        let mut seen_urls = std::collections::HashSet::new();

        for key in &options.target_keys {
            let Some(asset) = self.platforms.get(key) else {
                continue;
            };
            let url = resolve_sparkle_url(&asset.url, options.base_url.as_deref());
            if !seen_urls.insert(url.clone()) {
                continue;
            }
            let arch = sparkle_arch_for_target(key);
            items.push((url, asset, arch));
        }

        if items.is_empty() {
            return None;
        }

        let pub_date = format_rfc2822_utc(self.published_at);
        let mut xml = String::with_capacity(512 + items.len() * 256);
        xml.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
        xml.push_str("<rss version=\"2.0\" xmlns:sparkle=\"http://www.andymatuschak.org/xml-namespaces/sparkle\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n");
        xml.push_str("  <channel>\n");
        xml.push_str(&format!(
            "    <title>{}</title>\n",
            escape_xml(&options.title)
        ));

        for (url, asset, arch) in items {
            xml.push_str("    <item>\n");
            xml.push_str(&format!(
                "      <title>Version {}</title>\n",
                escape_xml(&self.version)
            ));
            xml.push_str(&format!("      <pubDate>{pub_date}</pubDate>\n"));
            xml.push_str(&format!(
                "      <sparkle:version>{}</sparkle:version>\n",
                self.build
            ));
            xml.push_str(&format!(
                "      <sparkle:shortVersionString>{}</sparkle:shortVersionString>\n",
                escape_xml(&self.version)
            ));
            if !options.minimum_system_version.is_empty() {
                xml.push_str(&format!(
                    "      <sparkle:minimumSystemVersion>{}</sparkle:minimumSystemVersion>\n",
                    escape_xml(&options.minimum_system_version)
                ));
            }
            if let Some(notes) = self.notes.as_deref().filter(|s| !s.trim().is_empty()) {
                xml.push_str(&format!(
                    "      <description>{}</description>\n",
                    escape_xml(notes)
                ));
            }
            xml.push_str(&format!(
                "      <enclosure url=\"{}\" type=\"application/octet-stream\"",
                escape_xml(&url)
            ));
            if let Some(size) = asset.size_bytes {
                xml.push_str(&format!(" length=\"{size}\""));
            }
            if let Some(sig) = asset.signature.as_deref().filter(|s| !s.is_empty()) {
                xml.push_str(&format!(" sparkle:edSignature=\"{}\"", escape_xml(sig)));
            }
            if let Some(arch) = arch {
                xml.push_str(&format!(" sparkle:os=\"macos\" sparkle:cpu=\"{arch}\""));
            }
            xml.push_str(" />\n");
            xml.push_str("    </item>\n");
        }

        xml.push_str("  </channel>\n</rss>\n");
        Some(xml)
    }
}

fn sparkle_arch_for_target(target: &str) -> Option<&'static str> {
    if target.contains("aarch64") || target.contains("arm64") {
        Some("arm64")
    } else if target.contains("x86_64") || target.contains("amd64") {
        Some("x86_64")
    } else {
        None
    }
}

fn resolve_sparkle_url(url: &str, base_url: Option<&str>) -> String {
    if url.contains("://") {
        return url.to_owned();
    }
    match base_url {
        Some(base) => format!(
            "{}/{}",
            base.trim_end_matches('/'),
            url.trim_start_matches('/')
        ),
        None => url.to_owned(),
    }
}

fn escape_xml(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn format_rfc2822_utc(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;
    let weekday = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][days.rem_euclid(7) as usize];
    let (year, month, day) = civil_from_days(days);
    let month_name = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][(month - 1) as usize];
    format!("{weekday}, {day:02} {month_name} {year:04} {hour:02}:{minute:02}:{second:02} +0000")
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}
