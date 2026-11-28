use super::HtmlAttributes;
use serde::Serialize;
use serde_json::{Map, Value};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DomEvent {
    Click,
    DoubleClick,
    Submit,
    Input,
    Change,
    Focus,
    Blur,
    KeyDown,
    KeyUp,
}

impl DomEvent {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::DoubleClick => "dblclick",
            Self::Submit => "submit",
            Self::Input => "input",
            Self::Change => "change",
            Self::Focus => "focus",
            Self::Blur => "blur",
            Self::KeyDown => "keydown",
            Self::KeyUp => "keyup",
        }
    }
}

/// 动作参数保持为数据，浏览器不把服务端声明当成 JavaScript 表达式执行。
#[derive(Clone, Debug, Serialize)]
pub struct EventAction {
    method: String,
    params: Vec<Value>,
    metadata: Map<String, Value>,
    value: bool,
    key: Option<String>,
    prevent: bool,
    #[serde(rename = "self")]
    self_only: bool,
    debounce: u64,
    throttle: Option<u64>,
}

impl EventAction {
    pub fn new(method: impl Into<String>) -> Self {
        Self {
            method: method.into(),
            params: Vec::new(),
            metadata: Map::new(),
            value: false,
            key: None,
            prevent: false,
            self_only: false,
            debounce: 0,
            throttle: None,
        }
    }

    pub fn arguments(mut self, params: impl IntoIterator<Item = Value>) -> Self {
        self.params = params.into_iter().collect();
        self
    }

    pub fn metadata(mut self, metadata: Map<String, Value>) -> Self {
        self.metadata = metadata;
        self
    }

    /// 将触发控件的值追加为最后一个参数，checkbox 和多选保留 bool 或数组类型。
    pub fn value(mut self) -> Self {
        self.value = true;
        self
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn prevent_default(mut self) -> Self {
        self.prevent = true;
        self
    }

    pub fn self_only(mut self) -> Self {
        self.self_only = true;
        self
    }

    pub fn debounce(mut self, delay: Duration) -> Self {
        self.debounce = wire_milliseconds(delay);
        self.throttle = None;
        self
    }

    pub fn throttle(mut self, interval: Duration) -> Self {
        self.throttle = Some(wire_milliseconds(interval));
        self.debounce = 0;
        self
    }
}

/// wire 上的计时器取整数毫秒；超出 `u64` 的时长饱和到上限，延时是展示参数，不值得让渲染失败。
fn wire_milliseconds(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

impl HtmlAttributes {
    pub fn on(self, event: DomEvent, action: EventAction) -> Self {
        self.data(
            format!("livecell-on-{}", event.as_str()),
            serde_json::to_string(&action).expect("event action contains JSON values"),
        )
    }
}
