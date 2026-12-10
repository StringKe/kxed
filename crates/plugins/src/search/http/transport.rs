use super::HttpClient;
use crate::search::SearchError;
use kxed_utils::log_gate::LogWindow;
use reqwest::{RequestBuilder, Response, StatusCode};

/// 成功回包的字节上限：`MAX_ANALYTICS_ROWS + 1` 行按平均每行 640 字节约 61 MiB，100000 条 bulk 结果按每条约 200 字节约 19 MiB，都在上限以内。
pub(crate) const MAX_REPLY_BYTES: usize = 64 * 1024 * 1024;
/// 非 2xx 回包只用来细分错误种类，超过上限时按状态码分类。
const MAX_ERROR_REPLY_BYTES: usize = 1024 * 1024;

impl HttpClient {
    pub(crate) async fn fetch(
        &self,
        builder: RequestBuilder,
        operation: &'static str,
    ) -> Result<Response, SearchError> {
        builder
            .send()
            .await
            .map_err(|error| self.unreachable(operation, &error, false))
    }

    /// 发送并取回状态与正文；非 2xx 状态按凭据错误与其他拒绝分别限频记日志，供 JSON 回包与 Typesense 导入共用。
    #[cfg(any(
        feature = "search-elasticsearch",
        feature = "search-opensearch",
        feature = "search-meilisearch",
        feature = "search-typesense",
        feature = "analytics-lake"
    ))]
    pub(crate) async fn text(
        &self,
        builder: RequestBuilder,
        operation: &'static str,
    ) -> Result<(StatusCode, String), SearchError> {
        let response = self.fetch(builder, operation).await?;
        let (status, text) = self.read(response, operation).await?;
        if !status.is_success() {
            self.log_status(operation, status);
        }
        Ok((status, text))
    }

    #[cfg(any(
        feature = "search-elasticsearch",
        feature = "search-opensearch",
        feature = "search-meilisearch",
        feature = "search-typesense",
        feature = "analytics-lake"
    ))]
    /// 404 与 409 多是探测索引、别名是否存在的预期结果，由调用方判断，不记日志也不占限频窗口。
    fn log_status(&self, operation: &'static str, status: StatusCode) {
        static AUTH_GATE: LogWindow = LogWindow::default_window();
        static REJECT_GATE: LogWindow = LogWindow::default_window();
        if matches!(status, StatusCode::NOT_FOUND | StatusCode::CONFLICT) {
            return;
        }
        if super::is_auth_failure(status) {
            if let Some(suppressed) = AUTH_GATE.admit_now() {
                tracing::error!(
                    engine = self.engine,
                    operation,
                    status = status.as_u16(),
                    suppressed,
                    "search engine rejected the credentials, check the engine auth configuration"
                );
            }
        } else if let Some(suppressed) = REJECT_GATE.admit_now() {
            tracing::warn!(
                engine = self.engine,
                operation,
                status = status.as_u16(),
                suppressed,
                "search engine rejected a request"
            );
        }
    }

    /// 发送失败与读回包失败共用一个限频窗口，`body` 区分失败发生在哪个阶段。
    fn unreachable(
        &self,
        operation: &'static str,
        error: &reqwest::Error,
        body: bool,
    ) -> SearchError {
        static GATE: LogWindow = LogWindow::default_window();
        if let Some(suppressed) = GATE.admit_now() {
            tracing::warn!(
                engine = self.engine,
                operation,
                timeout = error.is_timeout(),
                connect = error.is_connect(),
                body,
                suppressed,
                "search engine request failed"
            );
        }
        SearchError::Unavailable
    }

    /// 按块累计读取回包。成功回包超过上限返回 `Engine`；非 2xx 回包超过上限时正文按空返回，由调用方按状态码分类。
    pub(crate) async fn read(
        &self,
        mut response: Response,
        operation: &'static str,
    ) -> Result<(StatusCode, String), SearchError> {
        let status = response.status();
        let limit = if status.is_success() {
            MAX_REPLY_BYTES
        } else {
            MAX_ERROR_REPLY_BYTES
        };
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| self.unreachable(operation, &error, true))?
        {
            if body.len() + chunk.len() > limit {
                if !status.is_success() {
                    return Ok((status, String::new()));
                }
                return Err(SearchError::Engine(format!(
                    "{} {operation} reply exceeds {limit} bytes",
                    self.engine
                )));
            }
            body.extend_from_slice(&chunk);
        }
        let text = String::from_utf8(body)
            .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned());
        Ok((status, text))
    }
}
