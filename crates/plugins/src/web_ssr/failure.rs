use rquickjs::{Coerced, Ctx, Object, Value};
use std::fmt;

const MAX_CAUSE_DEPTH: usize = 4;
const MAX_VALUE_CHARS: usize = 4096;

const BROWSER_GLOBALS: &[&str] = &[
    "window",
    "document",
    "location",
    "navigator",
    "history",
    "self",
    "screen",
    "matchMedia",
    "getComputedStyle",
    "requestAnimationFrame",
    "cancelAnimationFrame",
    "addEventListener",
    "removeEventListener",
    "dispatchEvent",
    "innerWidth",
    "innerHeight",
    "scrollTo",
    "postMessage",
    "localStorage",
    "sessionStorage",
    "indexedDB",
    "structuredClone",
];

/// 脚本抛出的异常或其它值，保留类型、消息、JS 堆栈与 cause 链，供日志字段与 Display 共用。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ScriptError {
    pub name: String,
    pub message: String,
    pub stack: String,
    pub cause: Option<Box<ScriptError>>,
}

impl ScriptError {
    pub(crate) fn from_caught(err: &rquickjs::CaughtError<'_>) -> Self {
        match err {
            rquickjs::CaughtError::Exception(ex) => describe_object(ex.as_object(), 0),
            rquickjs::CaughtError::Value(val) => describe_value(&val.clone()),
            rquickjs::CaughtError::Error(e) => Self {
                name: String::new(),
                message: e.to_string(),
                stack: String::new(),
                cause: None,
            },
        }
    }

    pub(crate) fn from_js_value<'js>(val: &Value<'js>) -> Self {
        describe_value(val)
    }

    fn format_head(&self) -> String {
        match (self.name.is_empty(), self.message.is_empty()) {
            (true, _) => self.message.clone(),
            (false, true) => self.name.clone(),
            (false, false) => format!("{}: {}", self.name, self.message),
        }
    }
}

impl fmt::Display for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format_head())?;
        if !self.stack.trim().is_empty() {
            write!(f, "\n{}", self.stack)?;
        }
        let mut cause = self.cause.as_deref();
        while let Some(err) = cause {
            write!(f, "\nCaused by: {}", err.format_head())?;
            cause = err.cause.as_deref();
        }
        Ok(())
    }
}

pub(crate) fn is_error_like(val: &Value<'_>) -> bool {
    if val.is_error() {
        return true;
    }
    let Some(obj) = val.as_object() else {
        return false;
    };
    obj.contains_key("message").unwrap_or(false)
        && (obj.contains_key("stack").unwrap_or(false) || obj.contains_key("name").unwrap_or(false))
}

fn describe_value<'js>(val: &Value<'js>) -> ScriptError {
    describe_value_at(val, 0)
}

fn describe_value_at<'js>(val: &Value<'js>, depth: usize) -> ScriptError {
    if is_error_like(val) {
        if let Some(obj) = val.as_object() {
            return describe_object(obj, depth);
        }
    }
    if val.is_string() {
        let text = val
            .get::<Coerced<String>>()
            .map(|text| text.0)
            .unwrap_or_default();
        return ScriptError {
            name: "Uncaught string".to_owned(),
            message: truncate(&text),
            stack: String::new(),
            cause: None,
        };
    }
    if val.is_object() || val.is_function() {
        let rendered = val
            .ctx()
            .json_stringify(val.clone())
            .ok()
            .flatten()
            .and_then(|json| json.to_string().ok())
            .unwrap_or_else(|| format!("<{}>", val.type_name()));
        return ScriptError {
            name: format!("Uncaught {}", val.type_name()),
            message: truncate(&rendered),
            stack: String::new(),
            cause: None,
        };
    }
    if !val.is_symbol() && !val.is_big_int() {
        if let Ok(Coerced(text)) = val.get::<Coerced<String>>() {
            return ScriptError {
                name: format!("Uncaught {}", val.type_name()),
                message: truncate(&text),
                stack: String::new(),
                cause: None,
            };
        }
    }
    ScriptError {
        name: format!("Uncaught {}", val.type_name()),
        message: format!("<{}>", val.type_name()),
        stack: String::new(),
        cause: None,
    }
}

fn describe_object<'js>(obj: &Object<'js>, depth: usize) -> ScriptError {
    let name = read_string(obj, "name").unwrap_or_default();
    let raw_message = read_string(obj, "message").unwrap_or_default();
    let mut message = raw_message.clone();
    if name == "ReferenceError" {
        if let Some(global) = missing_browser_global(&raw_message, obj) {
            message = format!(
                "{raw_message}\nkxed web_ssr: browser global '{global}' is not available during SSR; read it in an effect callback / onSettled or guard with isServer"
            );
        }
    }
    let stack = read_string(obj, "stack").unwrap_or_default();
    let cause = (depth < MAX_CAUSE_DEPTH)
        .then(|| obj.get::<_, Option<Value<'js>>>("cause").ok().flatten())
        .flatten()
        .filter(|cause| !cause.is_undefined() && !cause.is_null())
        .map(|cause| Box::new(describe_value_at(&cause, depth + 1)));
    ScriptError {
        name,
        message: truncate(&message),
        stack: truncate(&stack),
        cause,
    }
}

/// 只在 ReferenceError 的消息里识别沙箱缺失的浏览器全局，不改写 `typeof window === "undefined"` 等常规判断。
fn missing_browser_global<'js>(message: &str, obj: &Object<'js>) -> Option<&'static str> {
    let candidate = message
        .strip_suffix(" is not defined")
        .or_else(|| {
            message
                .strip_prefix("'")
                .and_then(|rest| rest.strip_suffix("' is not defined"))
        })
        .or_else(|| {
            message
                .strip_prefix('"')
                .and_then(|rest| rest.strip_suffix("\" is not defined"))
        })?;
    let candidate = candidate.strip_prefix("globalThis.").unwrap_or(candidate);
    let global = BROWSER_GLOBALS
        .iter()
        .copied()
        .find(|global| *global == candidate)?;
    if obj.ctx().globals().contains_key(global).unwrap_or(true) {
        return None;
    }
    Some(global)
}

fn read_string<'js>(obj: &Object<'js>, key: &str) -> Option<String> {
    if key == "stack" {
        return obj.get::<_, Option<String>>(key).ok().flatten();
    }
    let value: Option<Coerced<String>> = obj.get(key).ok().flatten();
    value.map(|text| text.0)
}

fn truncate(text: &str) -> String {
    if text.chars().count() <= MAX_VALUE_CHARS {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(MAX_VALUE_CHARS).collect();
    out.push_str("... (truncated)");
    out
}

pub(crate) fn format_caught_error(err: &rquickjs::CaughtError<'_>) -> String {
    ScriptError::from_caught(err).to_string()
}

pub(crate) fn format_js_value<'js>(ctx: &Ctx<'js>, val: Value<'js>) -> String {
    if is_error_like(&val) {
        return describe_value(&val).to_string();
    }
    if val.is_string() {
        return val
            .get::<Coerced<String>>()
            .map(|text| text.0)
            .unwrap_or_default();
    }
    if val.is_undefined() {
        return "undefined".to_owned();
    }
    if val.is_null() {
        return "null".to_owned();
    }
    if let Ok(Some(json)) = ctx.json_stringify(val.clone()) {
        if let Ok(s) = json.to_string() {
            return s;
        }
    }
    format!("{val:?}")
}
