use super::ConfigError;

/// `server.http.compression` 段。尚无字段时任何键都按未知字段拒绝，保持 fail-closed。
#[derive(Default, serde::Deserialize)]
pub(super) struct CompressionSection {}

/// 公网 HTTP listener 的响应压缩设置，由 `protocol::http::compression::layer` 消费。
#[derive(Clone, Debug)]
pub(crate) struct CompressionSettings;

pub(super) fn defaults() -> serde_json::Value {
    serde_json::json!({})
}

impl CompressionSection {
    pub(super) fn settings(&self) -> Result<Option<CompressionSettings>, ConfigError> {
        Ok(None)
    }
}
