use crate::session::{Session, SessionError};
use kxed_core::AppErr;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

const FLASH_KEY: &str = "kxed.session.flash";
const AGED_FLASH_KEY: &str = "kxed.session.flash_aged";
const INPUT_FLASH: &str = "kxed.input";

/// [`Session::take_input`] 读回的一次性表单输入与逐字段校验错误，`errors` 结构与 422 响应体的 `fields` 一致。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlashedInput<T> {
    /// 已脱敏敏感字段后的原始表单数据。
    pub input: T,
    /// 按字段名归组的校验错误消息列表。
    pub errors: BTreeMap<String, Vec<String>>,
}

impl Session {
    /// 写入仅保留至下一次接触会话的请求结束的一次性闪存值，计入 `session.max_record_bytes` 配额。
    pub async fn flash(&self, key: &str, value: impl Serialize) -> Result<(), SessionError> {
        let value =
            serde_json::to_value(value).map_err(tower_sessions_core::session::Error::from)?;
        let mut fresh = self.flash_map(FLASH_KEY).await?;
        fresh.insert(key.to_owned(), value);
        self.insert_value(FLASH_KEY, Value::Object(fresh)).await?;
        Ok(())
    }

    /// 读取并立即移除 `key` 对应的闪存值（同时覆盖上一次请求与当前请求内写入的条目）。
    pub async fn take_flash<T: DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<T>, SessionError> {
        for slot in [AGED_FLASH_KEY, FLASH_KEY] {
            let mut flashes = self.flash_map(slot).await?;
            let Some(value) = flashes.remove(key) else {
                continue;
            };
            if flashes.is_empty() {
                self.remove_value(slot).await?;
            } else {
                self.insert_value(slot, Value::Object(flashes)).await?;
            }
            let value =
                serde_json::from_value(value).map_err(tower_sessions_core::session::Error::from)?;
            return Ok(Some(value));
        }
        Ok(None)
    }

    /// 表单校验失败重定向前闪存原始输入与 `error` 中的字段级错误；字段名含 `password`（忽略大小写，递归嵌套对象）的项自动脱敏。
    pub async fn flash_input(
        &self,
        input: &impl Serialize,
        error: &AppErr,
    ) -> Result<(), SessionError> {
        self.flash_input_except(input, error, &[]).await
    }

    /// 除自动脱敏密码字段外，额外排除 `except` 指定的敏感字段名（字符串置为空串以保持反序列化兼容，非字符串字段直接移除）。
    pub async fn flash_input_except(
        &self,
        input: &impl Serialize,
        error: &AppErr,
        except: &[&str],
    ) -> Result<(), SessionError> {
        let mut input =
            serde_json::to_value(input).map_err(tower_sessions_core::session::Error::from)?;
        redact(&mut input, except);
        let mut errors: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (field, message) in error.field_errors() {
            errors
                .entry(field.clone())
                .or_default()
                .push(message.clone());
        }
        self.flash(INPUT_FLASH, FlashedInput { input, errors })
            .await
    }

    /// 读取并移除 [`Session::flash_input`] 或 [`Session::flash_input_except`] 保存的表单输入与字段错误。
    pub async fn take_input<T: DeserializeOwned>(
        &self,
    ) -> Result<Option<FlashedInput<T>>, SessionError> {
        self.take_flash(INPUT_FLASH).await
    }

    async fn flash_map(&self, slot: &str) -> Result<Map<String, Value>, SessionError> {
        Ok(match self.get_value(slot).await? {
            Some(Value::Object(flashes)) => flashes,
            _ => Map::new(),
        })
    }
}

fn excluded(field: &str, except: &[&str]) -> bool {
    field.to_ascii_lowercase().contains("password") || except.contains(&field)
}

fn redact(value: &mut Value, except: &[&str]) {
    match value {
        Value::Object(fields) => {
            fields.retain(|field, nested| !excluded(field, except) || nested.is_string());
            for (field, nested) in fields.iter_mut() {
                if excluded(field, except) {
                    *nested = Value::String(String::new());
                } else {
                    redact(nested, except);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| redact(item, except)),
        _ => {}
    }
}

/// 在已加载或已修改会话的请求写回前推进闪存代际：清除上一轮未读取的条目，并将本轮新写入的条目转为待读状态。
pub(crate) async fn age(session: &tower_sessions_core::Session) {
    let aged = session.get_value(AGED_FLASH_KEY).await.ok().flatten();
    let fresh = session.get_value(FLASH_KEY).await.ok().flatten();
    // 仅在确实存在闪存键时执行修改，避免将只读会话误标为已修改而触发额外落库。
    match (aged, fresh) {
        (_, Some(fresh)) => {
            let _ = session.remove_value(FLASH_KEY).await;
            let _ = session.insert_value(AGED_FLASH_KEY, fresh).await;
        }
        (Some(_), None) => {
            let _ = session.remove_value(AGED_FLASH_KEY).await;
        }
        (None, None) => {}
    }
}
