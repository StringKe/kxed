use super::{config_error, ConfigError, ConfigSection, ServerSection};
use std::sync::Arc;

const MIN_BYTES_FLOOR: u64 = 32;
const MIN_BYTES_CEILING: u64 = 16 * 1024 * 1024;

/// `server.http.compression` 段。字段在 feature 关闭时照常反序列化，`enabled` 才要求编译了 compression。
#[derive(serde::Deserialize)]
pub(super) struct CompressionSection {
    enabled: bool,
    min_bytes: u64,
    encodings: Vec<String>,
    level: CompressionLevel,
    content_types: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CompressionLevel {
    Default,
    Fastest,
    Best,
}

/// 公网 HTTP listener 的响应压缩设置，由 `protocol::http::compression::layer` 消费。
#[cfg_attr(not(feature = "compression"), allow(dead_code))]
#[derive(Clone, Debug)]
pub(crate) struct CompressionSettings {
    pub(crate) min_bytes: u64,
    pub(crate) gzip: bool,
    pub(crate) br: bool,
    pub(crate) zstd: bool,
    pub(crate) level: CompressionLevel,
    /// 小写的 content-type 前缀，响应的 content-type 以其中之一开头才压缩。
    pub(crate) content_types: Arc<[String]>,
}

pub(super) fn defaults() -> serde_json::Value {
    serde_json::json!({
        "enabled": false,
        "min_bytes": 1024,
        "encodings": ["gzip", "br", "zstd"],
        "level": "default",
        "content_types": [
            "text/",
            "application/json",
            "application/javascript",
            "application/xml",
            "image/svg+xml",
            "application/wasm"
        ]
    })
}

impl CompressionSection {
    pub(super) fn settings(&self) -> Result<Option<CompressionSettings>, ConfigError> {
        if !self.enabled {
            return Ok(None);
        }
        if !cfg!(feature = "compression") {
            return Err(error(
                "http.compression.enabled requires kxed built with feature compression",
            ));
        }
        if !(MIN_BYTES_FLOOR..=MIN_BYTES_CEILING).contains(&self.min_bytes) {
            return Err(error(format!(
                "http.compression.min_bytes must be in {MIN_BYTES_FLOOR}..={MIN_BYTES_CEILING}"
            )));
        }
        let (mut gzip, mut br, mut zstd) = (false, false, false);
        for (index, encoding) in self.encodings.iter().enumerate() {
            let slot = match encoding.trim() {
                "gzip" => &mut gzip,
                "br" => &mut br,
                "zstd" => &mut zstd,
                _ => {
                    return Err(error(format!(
                        "http.compression.encodings[{index}] must be one of gzip, br, zstd"
                    )))
                }
            };
            if std::mem::replace(slot, true) {
                return Err(error(format!(
                    "http.compression.encodings[{index}] is listed twice"
                )));
            }
        }
        if !(gzip || br || zstd) {
            return Err(error("http.compression.encodings must not be empty"));
        }
        let content_types = self
            .content_types
            .iter()
            .enumerate()
            .map(|(index, value)| {
                let value = value.trim().to_ascii_lowercase();
                if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_graphic()) {
                    Err(error(format!(
                        "http.compression.content_types[{index}] must be a non-empty content-type prefix"
                    )))
                } else {
                    Ok(value)
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        if content_types.is_empty() {
            return Err(error("http.compression.content_types must not be empty"));
        }
        Ok(Some(CompressionSettings {
            min_bytes: self.min_bytes,
            gzip,
            br,
            zstd,
            level: self.level,
            content_types: content_types.into(),
        }))
    }
}

fn error(message: impl Into<String>) -> ConfigError {
    config_error(ServerSection::NAMESPACE, message)
}
