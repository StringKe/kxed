//! 类型安全表单提取器：把 Fly `create` / `update` / `ResourceAction` 收到的 `serde_json::Value`
//! 归一化为强类型值，兼容浏览器表单字符串与 JSON 原生类型，校验失败直接返回带字段名与多语言目录文案的 `ResourceError`。

use super::{ResourceError, ResourceErrorKind};
use crate::sdui::fields::secret::{SECRET_EXISTING_SENTINEL, SECRET_MASK_PLACEHOLDER};
use serde_json::{Map, Value};

#[cfg(test)]
mod tests;

/// 针对一次表单提交对象的类型安全提取器。
#[derive(Clone, Copy, Debug)]
pub struct FormData<'a> {
    map: Option<&'a Map<String, Value>>,
}

impl<'a> FormData<'a> {
    /// 从提交的 `Value` 构造提取器；非对象时所有字段视为缺失。
    pub fn new(value: &'a Value) -> Self {
        Self {
            map: value.as_object(),
        }
    }

    /// 直接从 JSON 对象映射构造提取器。
    pub const fn from_map(map: &'a Map<String, Value>) -> Self {
        Self { map: Some(map) }
    }

    /// 读取原始 JSON 值，支持顶层键与点分嵌套路径（如 `config.port`）。
    pub fn raw(&self, field: &str) -> Option<&'a Value> {
        let map = self.map?;
        if let Some(direct) = map.get(field) {
            return Some(direct);
        }
        let (head, rest) = field.split_once('.')?;
        let mut current = map.get(head)?;
        for segment in rest.split('.') {
            current = match current {
                Value::Object(entries) => entries.get(segment)?,
                Value::Array(items) => items.get(segment.parse::<usize>().ok()?)?,
                _ => return None,
            };
        }
        Some(current)
    }

    /// 提取必填字符串：自动 `trim`，缺失、`null` 或空白串返回带字段名的 `Invalid` 错误。
    pub fn required_str(&self, field: &str) -> Result<String, ResourceError> {
        match self.raw(field) {
            None | Some(Value::Null) => Err(field_error(field, "fly-form-required")),
            Some(Value::String(text)) => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    Err(field_error(field, "fly-form-required"))
                } else {
                    Ok(trimmed.to_string())
                }
            }
            Some(_) => Err(field_error(field, "fly-form-invalid-string")),
        }
    }

    /// 提取可选字符串：缺失、`null`、空串或纯空白统一归一化为 `None`。
    pub fn opt_trimmed(&self, field: &str) -> Option<String> {
        match self.raw(field)? {
            Value::String(text) => {
                let trimmed = text.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            }
            _ => None,
        }
    }

    /// 提取脱敏密钥字段（配合 `sdui::SecretInput` 使用）：
    /// 缺失、`null`、空串、纯空白、布尔标记或 `SecretInput` 脱敏哨兵统一返回 `None`（保持不变），
    /// 用户填入新密钥时原样返回 `Some(secret)`（不做首尾裁剪）。
    pub fn opt_secret(&self, field: &str) -> Option<String> {
        match self.raw(field)? {
            Value::String(text) => {
                if text.trim().is_empty()
                    || text == SECRET_EXISTING_SENTINEL
                    || text == SECRET_MASK_PLACEHOLDER
                {
                    None
                } else {
                    Some(text.clone())
                }
            }
            _ => None,
        }
    }

    /// 提取必填有符号整数：同时兼容 JSON 数字（`42`）与表单字符串（`"42"`）。
    pub fn i64_lenient(&self, field: &str) -> Result<i64, ResourceError> {
        self.opt_i64_lenient(field)?
            .ok_or_else(|| field_error(field, "fly-form-required"))
    }

    /// 提取可选有符号整数：缺失、`null`、空串或纯空白归一化为 `Ok(None)`，非法格式返回 `Invalid`。
    pub fn opt_i64_lenient(&self, field: &str) -> Result<Option<i64>, ResourceError> {
        match self.raw(field) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Number(number)) => number
                .as_i64()
                .map(Some)
                .ok_or_else(|| field_error(field, "fly-form-invalid-integer")),
            Some(Value::String(text)) => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    return Ok(None);
                }
                trimmed
                    .parse::<i64>()
                    .map(Some)
                    .map_err(|_| field_error(field, "fly-form-invalid-integer"))
            }
            Some(_) => Err(field_error(field, "fly-form-invalid-integer")),
        }
    }

    /// 提取必填无符号整数：同时兼容 JSON 非负整数（`42`）与表单字符串（`"42"`）。
    pub fn u64_lenient(&self, field: &str) -> Result<u64, ResourceError> {
        self.opt_u64_lenient(field)?
            .ok_or_else(|| field_error(field, "fly-form-required"))
    }

    /// 提取可选无符号整数：缺失、`null`、空串或纯空白归一化为 `Ok(None)`，负数或非法格式返回 `Invalid`。
    pub fn opt_u64_lenient(&self, field: &str) -> Result<Option<u64>, ResourceError> {
        match self.raw(field) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Number(number)) => number
                .as_u64()
                .map(Some)
                .ok_or_else(|| field_error(field, "fly-form-invalid-unsigned")),
            Some(Value::String(text)) => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    return Ok(None);
                }
                trimmed
                    .parse::<u64>()
                    .map(Some)
                    .map_err(|_| field_error(field, "fly-form-invalid-unsigned"))
            }
            Some(_) => Err(field_error(field, "fly-form-invalid-unsigned")),
        }
    }

    /// 提取布尔值，缺失、`null` 或空串时返回 `Ok(default)`，非法格式返回带字段名的 `Invalid` 错误。
    pub fn bool_or(&self, field: &str, default: bool) -> Result<bool, ResourceError> {
        Ok(self.opt_bool(field)?.unwrap_or(default))
    }

    /// 提取可选布尔值：兼容 JSON `bool`、数字 `1`/`0` 与常见表单字符串（`"true"`/`"false"`/`"1"`/`"0"`/`"on"`/`"off"`/`"yes"`/`"no"`，大小写不敏感）。
    pub fn opt_bool(&self, field: &str) -> Result<Option<bool>, ResourceError> {
        match self.raw(field) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(flag)) => Ok(Some(*flag)),
            Some(Value::Number(number)) => match number.as_i64() {
                Some(1) => Ok(Some(true)),
                Some(0) => Ok(Some(false)),
                _ => Err(field_error(field, "fly-form-invalid-boolean")),
            },
            Some(Value::String(text)) => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    return Ok(None);
                }
                match trimmed.to_ascii_lowercase().as_str() {
                    "true" | "1" | "on" | "yes" => Ok(Some(true)),
                    "false" | "0" | "off" | "no" => Ok(Some(false)),
                    _ => Err(field_error(field, "fly-form-invalid-boolean")),
                }
            }
            Some(_) => Err(field_error(field, "fly-form-invalid-boolean")),
        }
    }

    /// 提取字符串列表：兼容 JSON 字符串数组（`["a", "b"]`）与逗号分隔字符串（`"a, b"`），逐项 `trim` 并过滤空项。
    pub fn string_list(&self, field: &str) -> Vec<String> {
        match self.raw(field) {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|item| match item {
                    Value::String(text) => {
                        let trimmed = text.trim();
                        (!trimmed.is_empty()).then(|| trimmed.to_string())
                    }
                    Value::Number(number) => Some(number.to_string()),
                    _ => None,
                })
                .collect(),
            Some(Value::String(text)) => text
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect(),
            _ => Vec::new(),
        }
    }
}

fn field_error(field: &str, key: &'static str) -> ResourceError {
    ResourceError::builtin(ResourceErrorKind::Invalid, key).on_field(field)
}
