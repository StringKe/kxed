use super::HttpClient;
use crate::search::SearchError;
use kxed_core::server_version::Server;
use reqwest::RequestBuilder;
use serde_json::Value;

impl HttpClient {
    /// 启动建索引前核对服务端版本；只拒绝确认过旧的版本，请求被拒或回包认不出版本时放行，由后续真实调用报告原因。
    /// `request` 是调用方带好认证的版本查询，`field` 是版本串在 JSON 回包里的路径。
    pub(crate) async fn ensure_floor(
        &self,
        request: RequestBuilder,
        server: Server,
        field: &[&str],
    ) -> Result<(), SearchError> {
        let (status, text) = self.text(request, "server version").await?;
        let version = status
            .is_success()
            .then(|| version_of(&text, field))
            .flatten();
        server
            .ensure(version.as_deref().unwrap_or_default())
            .map_err(|message| {
                tracing::error!(%message, "search engine is below the supported floor");
                SearchError::unsupported(format!(
                    "the {} server is older than the supported floor",
                    server.name()
                ))
            })
    }
}

fn version_of(text: &str, field: &[&str]) -> Option<String> {
    let mut value: Value = serde_json::from_str(text).ok()?;
    for name in field {
        value = value.get_mut(*name)?.take();
    }
    value.as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::version_of;

    #[test]
    fn the_version_string_is_read_from_the_named_path() {
        let elasticsearch = r#"{"name":"n","version":{"number":"8.19.5"}}"#;
        assert_eq!(
            version_of(elasticsearch, &["version", "number"]).as_deref(),
            Some("8.19.5")
        );
        assert_eq!(
            version_of(r#"{"pkgVersion":"1.0.0"}"#, &["pkgVersion"]).as_deref(),
            Some("1.0.0")
        );
        assert_eq!(version_of("not json", &["version"]), None);
        assert_eq!(version_of(r#"{"version":7}"#, &["version"]), None);
    }
}
