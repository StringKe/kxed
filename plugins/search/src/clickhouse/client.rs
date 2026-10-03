use crate::http::HttpClient;
use crate::log_gate::LogGate;
use crate::SearchError;
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::Value;

/// 回包里的异常码头；有它时按码分类，没有时退回到 HTTP 状态码。
const EXCEPTION_CODE: &str = "x-clickhouse-exception-code";

/// 服务端过载（含 CPU 过载 745）、配额超限（201）、超时、网络、副本暂不可用与磁盘空间或 IO 失败，重试可能成功；
/// 磁盘与配额类按整批不可达处理，写满或配额窗口内的变更与导入页不进 dead letter。
const RETRYABLE: &[u32] = &[
    75, 159, 160, 201, 202, 203, 204, 209, 210, 236, 241, 242, 243, 252, 275, 285, 294, 319, 394,
    425, 439, 473, 745, 999,
];

/// 未知用户、密码错误或缺失、来源地址不允许、库与表授权缺失、认证失败：改配置或授权后才恢复，
/// 与 HTTP 引擎的 401、403 一样按整批不可达处理，不消耗 attempts。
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

/// 用户值只进入 `param_*` URL 参数，语句里只有 `{name:Type}` 占位符。
#[derive(Clone, Default)]
pub(super) struct Params {
    pairs: Vec<(String, String)>,
}

impl Params {
    pub(super) fn bind(&mut self, ty: &str, value: &str) -> String {
        let name = format!("p{}", self.pairs.len());
        self.named(&name, value);
        format!("{{{name}:{ty}}}")
    }

    /// 一组值按编码后长度装进尽量少的数组参数：ClickHouse HTTP 接口每个请求最多解析 1000 个参数，
    /// 单个参数值按 URL 编码后的长度受 `http_max_field_value_size`（默认 128 KiB）限制。
    pub(super) fn arrays(&mut self, ty: &str, values: &[String]) -> Vec<String> {
        let quoted = ty == "String" || ty.starts_with("DateTime");
        let mut placeholders = Vec::new();
        let mut items = Vec::new();
        let mut encoded = 0;
        for value in values {
            let item = if quoted {
                format!("'{}'", escape(value).replace('\'', "\\'"))
            } else {
                value.clone()
            };
            let size = encoded_len(&item) + ENCODED_SEPARATOR;
            if !items.is_empty() && encoded + size > ARRAY_PARAM_BYTES {
                placeholders.push(self.array(ty, std::mem::take(&mut items)));
                encoded = 0;
            }
            encoded += size;
            items.push(item);
        }
        if !items.is_empty() {
            placeholders.push(self.array(ty, items));
        }
        placeholders
    }

    fn array(&mut self, ty: &str, items: Vec<String>) -> String {
        let name = format!("p{}", self.pairs.len());
        let literal = format!("[{}]", items.join(","));
        self.pairs.push((format!("param_{name}"), literal));
        format!("{{{name}:Array({ty})}}")
    }

    pub(super) fn named(&mut self, name: &str, value: &str) {
        self.pairs.push((format!("param_{name}"), escape(value)));
    }

    pub(super) fn into_pairs(self) -> Vec<(String, String)> {
        self.pairs
    }
}

/// 低于服务端默认上限一半，留出方括号与其他参数的余量。
const ARRAY_PARAM_BYTES: usize = 64 * 1024;
/// 元素之间的逗号编码后是 `%2C`。
const ENCODED_SEPARATOR: usize = 3;

fn encoded_len(text: &str) -> usize {
    form_urlencoded::byte_serialize(text.as_bytes())
        .map(str::len)
        .sum()
}

/// 参数值按 escaped 文本格式解析，反斜杠与控制字符必须转义。
fn escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '\t' => escaped.push_str("\\t"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\0' => escaped.push_str("\\0"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// `JSONCompact` 结果：列名与按列类型规整后的值。
pub(super) struct Rows {
    pub(super) names: Vec<String>,
    pub(super) rows: Vec<Vec<Value>>,
}

#[derive(Deserialize)]
struct Compact {
    meta: Vec<Meta>,
    data: Vec<Vec<Value>>,
}

#[derive(Deserialize)]
struct Meta {
    name: String,
    #[serde(rename = "type")]
    ty: String,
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
        let limit = crate::http::MAX_REPLY_BYTES.to_string();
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

/// 老版本没有异常码头，回包正文以 `Code: N.` 开头。流式输出中途的异常追加在已输出的结果之后，由解码失败报错。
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

/// 64 位整数默认以字符串输出，这里按列类型还原为 JSON 数字；浮点列统一为 f64。
pub(super) fn decode(text: &str, operation: &'static str) -> Result<Rows, SearchError> {
    let compact: Compact = serde_json::from_str(text).map_err(|_| {
        SearchError::Engine(format!(
            "clickhouse {operation} returned an unreadable result"
        ))
    })?;
    let kinds: Vec<Kind> = compact.meta.iter().map(|meta| Kind::of(&meta.ty)).collect();
    let rows = compact
        .data
        .into_iter()
        .map(|row| {
            row.into_iter()
                .zip(&kinds)
                .map(|(value, kind)| kind.normalize(value))
                .collect()
        })
        .collect();
    Ok(Rows {
        names: compact.meta.into_iter().map(|meta| meta.name).collect(),
        rows,
    })
}

#[derive(Clone, Copy)]
enum Kind {
    Signed,
    Unsigned,
    Float,
    Other,
}

impl Kind {
    fn of(ty: &str) -> Self {
        let mut inner = ty;
        for wrapper in ["Nullable(", "LowCardinality("] {
            if let Some(rest) = inner
                .strip_prefix(wrapper)
                .and_then(|rest| rest.strip_suffix(')'))
            {
                inner = rest;
            }
        }
        match inner {
            "Int8" | "Int16" | "Int32" | "Int64" => Self::Signed,
            "UInt8" | "UInt16" | "UInt32" | "UInt64" => Self::Unsigned,
            "Float32" | "Float64" => Self::Float,
            _ => Self::Other,
        }
    }

    fn normalize(self, value: Value) -> Value {
        match (self, &value) {
            (Self::Signed, Value::String(text)) => text.parse::<i64>().map_or(value, Value::from),
            (Self::Unsigned, Value::String(text)) => text.parse::<u64>().map_or(value, Value::from),
            (Self::Float, Value::Number(number)) => {
                number.as_f64().map_or(Value::Null, Value::from)
            }
            (Self::Float, Value::String(_)) => Value::Null,
            _ => value,
        }
    }
}

/// 结果只有一列时按行取出文本，供 key 列表与系统表查询使用。
pub(super) fn text_cell(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
