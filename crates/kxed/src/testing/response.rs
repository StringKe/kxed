use reqwest::header::{HeaderMap, LOCATION};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

/// 断言失败消息里响应体最多带这么多字节，整页 HTML 不淹没失败原因。
const BODY_EXCERPT: usize = 2048;
const REDACTED: &str = "[redacted]";

/// 已读完响应体的 HTTP 响应：断言是同步方法，失败时 panic 并带上状态码与截断的响应体，位置指向测试里的调用行。
pub struct TestResponse {
    status: u16,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl TestResponse {
    /// 读完 `reqwest` 响应的响应体：`TestRequest::send` 拿到的流式响应读完后由此进入同一组断言。
    pub async fn read(response: reqwest::Response) -> Self {
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let body = response
            .bytes()
            .await
            .unwrap_or_else(|error| panic!("reading the {status} response body failed: {error}"));
        Self {
            status,
            headers,
            body: body.to_vec(),
        }
    }

    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    /// 按大小写不敏感的响应头名读取 ASCII 字符串值，不存在或含非可见 ASCII 时返回 `None`。
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|value| value.to_str().ok())
    }

    /// 常见 3xx/4xx 状态码与框架错误码的归因提示；断言失败时自动附在 panic 消息末尾。
    pub fn diagnosis(&self) -> Option<String> {
        super::diagnosis::of(self.status, &self.headers, &self.body)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.body
    }

    /// 响应体按 UTF-8 解码，非法字节替换成 U+FFFD。
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    #[track_caller]
    pub fn json<T: DeserializeOwned>(&self) -> T {
        match serde_json::from_slice(&self.body) {
            Ok(value) => value,
            Err(error) => self.fail(&format!("the body is not the expected JSON: {error}")),
        }
    }

    /// 按 RFC 6901 JSON Pointer（如 `"/data/id"`）提取子值并反序列化为 `T`。
    #[track_caller]
    pub fn json_path<T: DeserializeOwned>(&self, pointer: &str) -> T {
        self.check_pointer(pointer);
        let actual: Value = self.json();
        let Some(found) = actual.pointer(pointer) else {
            self.fail(&format!("JSON pointer {pointer} is absent"));
        };
        match serde_json::from_value(found.clone()) {
            Ok(value) => value,
            Err(error) => self.fail(&format!(
                "JSON value at {pointer} ({found}) cannot be decoded: {error}"
            )),
        }
    }

    /// 把每个 JSON Pointer 处的值换成 `"[redacted]"`，id、时间戳这类每次不同的字段因此能进快照。
    #[track_caller]
    pub fn json_redacted(&self, pointers: &[&str]) -> Value {
        let mut value: Value = self.json();
        for pointer in pointers {
            self.check_pointer(pointer);
            match value.pointer_mut(pointer) {
                Some(field) => *field = Value::String(REDACTED.to_owned()),
                None => self.fail(&format!("JSON pointer {pointer} is absent")),
            }
        }
        value
    }

    #[track_caller]
    pub fn assert_status(&self, status: u16) -> &Self {
        if self.status != status {
            self.fail(&format!("expected status {status}"));
        }
        self
    }

    /// 断言响应状态码为 2xx（`200..300`）。
    #[track_caller]
    pub fn assert_success(&self) -> &Self {
        if !(200..300).contains(&self.status) {
            self.fail("expected a 2xx success status");
        }
        self
    }

    /// 响应体包含 `expected`：对象只比 `expected` 写出的键，数组按位置逐个比且长度相同，其余值相等。
    #[track_caller]
    pub fn assert_json(&self, expected: impl Serialize) -> &Self {
        let expected = to_value(expected);
        let actual: Value = self.json();
        if let Some(path) = mismatch(&actual, &expected, String::new()) {
            self.fail(&format!(
                "the JSON differs from {expected} at {}",
                display(&path)
            ));
        }
        self
    }

    /// `pointer` 是 RFC 6901 JSON Pointer，例如 `/data/0/id`；不存在与值不等都失败。
    #[track_caller]
    pub fn assert_json_path(&self, pointer: &str, expected: impl Serialize) -> &Self {
        self.check_pointer(pointer);
        let expected = to_value(expected);
        let actual: Value = self.json();
        match actual.pointer(pointer) {
            Some(found) if *found == expected => self,
            Some(found) => self.fail(&format!("expected {expected} at {pointer}, found {found}")),
            None => self.fail(&format!(
                "expected {expected} at {pointer}, which is absent"
            )),
        }
    }

    #[track_caller]
    fn check_pointer(&self, pointer: &str) {
        if !pointer.is_empty() && !pointer.starts_with('/') {
            self.fail(&format!(
                "JSON Pointer must start with '/' (try \"/{pointer}\")"
            ));
        }
    }

    /// `AppErr::with_code` 写进响应体 `error` 字段的错误码。
    #[track_caller]
    pub fn assert_error_code(&self, code: &str) -> &Self {
        let actual: Option<Value> = serde_json::from_slice(&self.body).ok();
        let found = actual
            .as_ref()
            .and_then(|body| body.get("error"))
            .and_then(Value::as_str);
        if found != Some(code) {
            self.fail(&format!("expected error code {code}, found {found:?}"));
        }
        self
    }

    /// 断言响应为 422 `validation_failed` 且 `fields` 对象中含有 `field`。
    #[track_caller]
    pub fn assert_validation_error(&self, field: &str) -> &Self {
        if self.status != 422 {
            self.fail(&format!("expected 422 validation error on field {field:?}"));
        }
        self.assert_error_code("validation_failed");
        let actual: Value = self.json();
        let fields = actual.get("fields").and_then(Value::as_object);
        match fields {
            Some(map) if map.contains_key(field) => self,
            Some(map) => {
                let keys: Vec<&str> = map.keys().map(String::as_str).collect();
                self.fail(&format!(
                    "expected validation error on field {field:?}, found fields [{}]",
                    keys.join(", ")
                ));
            }
            None => self.fail(&format!(
                "expected validation error on field {field:?}, but `fields` is absent"
            )),
        }
    }

    #[track_caller]
    pub fn assert_header(&self, name: &str, value: &str) -> &Self {
        let found = self
            .headers
            .get(name)
            .map(|found| found.to_str().unwrap_or("<non-ASCII>"));
        if found != Some(value) {
            self.fail(&format!("expected header {name}: {value}, found {found:?}"));
        }
        self
    }

    #[track_caller]
    pub fn assert_header_present(&self, name: &str) -> &Self {
        if !self.headers.contains_key(name) {
            self.fail(&format!("expected header {name} to be present"));
        }
        self
    }

    #[track_caller]
    pub fn assert_no_header(&self, name: &str) -> &Self {
        if let Some(found) = self.headers.get(name) {
            let value = found.to_str().unwrap_or("<non-ASCII>");
            self.fail(&format!(
                "expected header {name} to be absent, found {value:?}"
            ));
        }
        self
    }

    #[track_caller]
    pub fn assert_see(&self, text: &str) -> &Self {
        if !self.text().contains(text) {
            self.fail(&format!("expected the body to contain {text:?}"));
        }
        self
    }

    #[track_caller]
    pub fn assert_dont_see(&self, text: &str) -> &Self {
        if self.text().contains(text) {
            self.fail(&format!("expected the body not to contain {text:?}"));
        }
        self
    }

    /// 测试客户端不跟随重定向，这里看到的是 handler 返回的 3xx 本身；`location` 与 `Location` 头逐字比较。
    #[track_caller]
    pub fn assert_redirect(&self, location: &str) -> &Self {
        let found = self
            .headers
            .get(LOCATION)
            .map(|found| found.to_str().unwrap_or("<non-ASCII>"));
        if !(300..400).contains(&self.status) || found != Some(location) {
            self.fail(&format!(
                "expected a redirect to {location}, found Location {found:?}"
            ));
        }
        self
    }

    #[track_caller]
    fn fail(&self, what: &str) -> ! {
        let text = self.text();
        let mut end = text.len().min(BODY_EXCERPT);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let more = if end < text.len() { " ..." } else { "" };
        let hint = self
            .diagnosis()
            .map(|note| format!("\ndiagnosis: {note}"))
            .unwrap_or_default();
        panic!(
            "{what}; the response was {} with body: {}{more}{hint}",
            self.status,
            &text[..end]
        )
    }
}

#[track_caller]
pub(super) fn to_value(expected: impl Serialize) -> Value {
    match serde_json::to_value(expected) {
        Ok(value) => value,
        Err(error) => panic!("the expected value is not JSON: {error}"),
    }
}

/// 第一个不符的位置，按 JSON Pointer 写；完全包含时为 `None`。
pub(super) fn mismatch(actual: &Value, expected: &Value, at: String) -> Option<String> {
    match (actual, expected) {
        (Value::Object(actual), Value::Object(expected)) => {
            expected.iter().find_map(|(key, value)| {
                let at = format!("{at}/{}", key.replace('~', "~0").replace('/', "~1"));
                match actual.get(key) {
                    Some(found) => mismatch(found, value, at),
                    None => Some(at),
                }
            })
        }
        (Value::Array(actual), Value::Array(expected)) if actual.len() == expected.len() => actual
            .iter()
            .zip(expected)
            .enumerate()
            .find_map(|(index, (found, value))| mismatch(found, value, format!("{at}/{index}"))),
        _ if actual == expected => None,
        _ => Some(at),
    }
}

pub(super) fn display(path: &str) -> &str {
    if path.is_empty() {
        "the root"
    } else {
        path
    }
}
