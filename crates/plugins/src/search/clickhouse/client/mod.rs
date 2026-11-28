mod params;
#[cfg(test)]
mod tests;
mod wire;

pub(super) use params::Params;
pub(super) use wire::{decode, text_cell, Rows};

use crate::search::http::HttpClient;
use crate::search::log_gate::LogGate;
use crate::search::SearchError;
use reqwest::{Method, StatusCode};

/// 回包里的异常码头；有它时按码分类，没有时退回到 HTTP 状态码。
const EXCEPTION_CODE: &str = "x-clickhouse-exception-code";

/// 服务端过载（含 CPU 过载 745）、配额超限（201）、超时、网络、副本暂不可用与磁盘空间或 IO 失败，重试可能成功；磁盘与配额类按整批不可达处理，写满或配额窗口内的变更与导入页不进 dead letter。
const RETRYABLE: &[u32] = &[
    75, 159, 160, 201, 202, 203, 204, 209, 210, 236, 241, 242, 243, 252, 275, 285, 294, 319, 394,
    425, 439, 473, 745, 999,
];

/// 未知用户、密码错误或缺失、来源地址不允许、库与表授权缺失、认证失败：改配置或授权后才恢复，与 HTTP 引擎的 401、403 一样按整批不可达处理，不消耗 attempts。
const CREDENTIALS: &[u32] = &[192, 193, 194, 195, 291, 497, 516];

/// 语句、参数、类型或对象名不成立，由调用方修正请求。
const CLIENT: &[u32] = &[
    6, 10, 16, 26, 27, 36, 38, 41, 43, 44, 46, 47, 53, 60, 62, 69, 70, 72, 81, 115, 117, 184, 215,
    352, 386, 456, 457,
];

/// 原生 SQL 带 `readonly=1`，它的 164 是调用方语句要写；其余请求的 164 来自用户 profile 只读或副本不活跃，按授权缺失处理。
const READONLY: u32 = 164;
pub(super) const RAW_QUERY: &str = "raw query";

pub(super) const UNKNOWN_TABLE: u32 = 60;
pub(super) const NOT_IMPLEMENTED: u32 = 48;

/// 请求失败的三种结局：没有回包、服务端声明可重试、服务端拒绝。
#[derive(Debug)]
pub(super) enum Failure {
    Unreachable,
    Retryable,
    Rejected(Option<u32>, SearchError),
}

impl From<Failure> for SearchError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Unreachable | Failure::Retryable => SearchError::Unavailable,
            Failure::Rejected(_, error) => error,
        }
    }
}

/// 以 POST 发送：URL 参数携带设置与查询参数，正文是语句或 `INSERT` 的数据行。
pub(super) async fn send(
    http: &HttpClient,
    mut pairs: Vec<(String, String)>,
    body: String,
    operation: &'static str,
) -> Result<String, Failure> {
    // 原生 SQL 的 `result_overflow_mode=break` 对字节上限同样生效，超限时静默截断而不报 truncated，只靠客户端回包上限。
    let breaks = pairs
        .iter()
        .any(|(name, value)| name == "result_overflow_mode" && value == "break");
    if !breaks {
        let limit = crate::search::http::MAX_REPLY_BYTES.to_string();
        pairs.insert(0, ("max_result_bytes".to_owned(), limit));
    }
    let mut url = reqwest::Url::parse("http://clickhouse.invalid/").map_err(|_| {
        Failure::Rejected(
            None,
            SearchError::Engine("clickhouse url could not be built".into()),
        )
    })?;
    url.query_pairs_mut().extend_pairs(pairs);
    let path = format!("?{}", url.query().unwrap_or_default());
    let builder = http
        .request(Method::POST, &path)
        .map_err(|error| Failure::Rejected(None, error))?;
    let response = http
        .fetch(builder.body(body), operation)
        .await
        .map_err(|_| Failure::Unreachable)?;
    let header_code = response
        .headers()
        .get(EXCEPTION_CODE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u32>().ok());
    let (status, text) = http
        .read(response, operation)
        .await
        .map_err(|error| match error {
            SearchError::Unavailable => Failure::Unreachable,
            other => Failure::Rejected(None, other),
        })?;
    if status.is_success() && header_code.is_none() {
        return Ok(text);
    }
    let code = header_code.or_else(|| body_code(&text));
    static AUTH_GATE: LogGate = LogGate::new();
    static REJECT_GATE: LogGate = LogGate::new();
    if is_credentials(status, code, operation) {
        if let Some(suppressed) = AUTH_GATE.admit() {
            tracing::error!(
                engine = http.engine(),
                operation,
                status = status.as_u16(),
                code,
                suppressed,
                "search engine rejected the credentials, check the engine auth configuration"
            );
        }
    } else if let Some(suppressed) = REJECT_GATE.admit() {
        tracing::warn!(
            engine = http.engine(),
            operation,
            status = status.as_u16(),
            code,
            suppressed,
            "search engine rejected a request"
        );
    }
    Err(classify(status, code, operation))
}

/// 响应头未附带异常码时，从以 `Code: N.` 开头的回包正文提取错误码；流式输出中途追加的异常在解码阶段拦截。
fn body_code(text: &str) -> Option<u32> {
    let rest = text.trim_start().strip_prefix("Code: ")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn is_credentials(status: StatusCode, code: Option<u32>, operation: &'static str) -> bool {
    match code {
        Some(READONLY) => operation != RAW_QUERY,
        Some(code) => CREDENTIALS.contains(&code),
        None => matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
    }
}

fn classify(status: StatusCode, code: Option<u32>, operation: &'static str) -> Failure {
    if is_credentials(status, code, operation) {
        return Failure::Retryable;
    }
    match code {
        Some(code) if RETRYABLE.contains(&code) => Failure::Retryable,
        Some(code) if code == READONLY || CLIENT.contains(&code) => Failure::Rejected(
            Some(code),
            SearchError::InvalidRequest(format!(
                "clickhouse rejected the {operation} request (code {code})"
            )),
        ),
        Some(code) => Failure::Rejected(
            Some(code),
            SearchError::Engine(format!("clickhouse {operation} failed (code {code})")),
        ),
        None if status.is_server_error()
            || status == StatusCode::TOO_MANY_REQUESTS
            || status == StatusCode::REQUEST_TIMEOUT =>
        {
            Failure::Retryable
        }
        None => Failure::Rejected(
            None,
            SearchError::Engine(format!(
                "clickhouse {operation} returned {}",
                status.as_u16()
            )),
        ),
    }
}
