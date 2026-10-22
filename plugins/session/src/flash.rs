use crate::{Session, SessionError};
use kxed_core::AppErr;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// 本次请求写入、留给下一次请求读的闪存。
const FLASH_KEY: &str = "kxed.session.flash";
/// 上一次请求写入、本次请求结束时清掉的闪存。
const AGED_FLASH_KEY: &str = "kxed.session.flash_aged";
/// `flash_input` 在闪存里占用的名字。
const INPUT_FLASH: &str = "kxed.input";

/// [`Session::take_input`] 读回的表单原输入与逐字段错误；`errors` 与 422 响应体的 `fields` 同形。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlashedInput<T> {
    pub input: T,
    pub errors: BTreeMap<String, Vec<String>>,
}

impl Session {
    /// 写一个只保留到下一次请求结束的值：下一次请求用 [`Session::take_flash`] 读出，没读到时随那次请求结束清掉。
    /// 闪存计入 `session.max_record_bytes`，超限按 session 写入拒绝处理。
    pub async fn flash(&self, key: &str, value: impl Serialize) -> Result<(), SessionError> {
        let value = serde_json::to_value(value).map_err(tower_sessions::session::Error::from)?;
        let mut fresh = self.flash_map(FLASH_KEY).await?;
        fresh.insert(key.to_owned(), value);
        self.insert_value(FLASH_KEY, Value::Object(fresh)).await?;
        Ok(())
    }

    /// 读出并删除闪存值，上一次请求与本次请求写入的都能读到。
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
                serde_json::from_value(value).map_err(tower_sessions::session::Error::from)?;
            return Ok(Some(value));
        }
        Ok(None)
    }

    /// 校验失败后重定向前调用：闪存表单原输入与 `error` 的逐字段错误（`validation_error(&report)` 的返回值）。
    /// 名字含 `password` 的字段（不分大小写，含嵌套对象）不落进 session，见 [`Session::flash_input_except`]。
    pub async fn flash_input(
        &self,
        input: &impl Serialize,
        error: &AppErr,
    ) -> Result<(), SessionError> {
        self.flash_input_except(input, error, &[]).await
    }

    /// 同 [`Session::flash_input`]，另外不闪存 `except` 里列出的字段名（如 `card_number`）；密码类字段总是排除。
    /// 排除的字符串字段存成空串，同一个 `T` 仍能读回；其余类型的排除字段直接去掉。
    pub async fn flash_input_except(
        &self,
        input: &impl Serialize,
        error: &AppErr,
        except: &[&str],
    ) -> Result<(), SessionError> {
        let mut input =
            serde_json::to_value(input).map_err(tower_sessions::session::Error::from)?;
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

    /// 读出并删除 [`Session::flash_input`] 存下的原输入与错误。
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

/// 密码会随 session 明文落进 Redis 或 SQL，回填页面时还会出现在 HTML 里，与 Laravel 的 `$dontFlash` 同样缺省排除。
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

/// 请求结束、保存之前调用：丢掉上一次请求留下且本次未读的闪存，本次写入的留给下一次请求。
/// 只在本次请求已载入或改过 session 时调用，record 已在内存里，这里的读写不再访问 backend。
pub(crate) async fn age(session: &tower_sessions::Session) {
    let aged = session.get_value(AGED_FLASH_KEY).await.ok().flatten();
    let fresh = session.get_value(FLASH_KEY).await.ok().flatten();
    // remove_value 无论键在不在都把 session 标为已修改，没有闪存时不能调用，否则每个请求都多一次保存。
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
