//! dispatch 应答与 Resident 业务错误把 `AppErr` 编进 wire，形状是 `(status, message, code, retry_after_secs, details, fields, failure)` 七元组，
//! `failure` 是 `Option<(FailureClass, bool)>`，即转换时记下的分类与 `may_have_executed`。WireShape 指纹只含类型名，
//! 布局由 `capabilities/resident/tests/integration/wire_golden.rs` 钉住，变化须抬升 `HELLO_VERSION`。

use super::{is_reserved_key, AppErr, Failure, FailureClass};
use axum::http::StatusCode;
use std::borrow::Cow;

type Owned = (
    u16,
    String,
    Option<String>,
    Option<u32>,
    Vec<(String, String)>,
    Vec<(String, String)>,
    Option<(FailureClass, bool)>,
);

impl serde::Serialize for AppErr {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let details: Vec<(&str, &str)> = self
            .details
            .iter()
            .map(|(key, value)| (key.as_ref(), value.as_str()))
            .collect();
        serde::Serialize::serialize(
            &(
                self.status.as_u16(),
                &self.message,
                self.code.as_deref(),
                self.retry_after_secs,
                details,
                &self.fields,
                self.failure
                    .map(|failure| (failure.class, failure.executed)),
            ),
            serializer,
        )
    }
}

impl<'de> serde::Deserialize<'de> for AppErr {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let (status, message, code, retry_after_secs, details, fields, failure) =
            <Owned as serde::Deserialize>::deserialize(deserializer)?;
        let status = StatusCode::from_u16(status).map_err(serde::de::Error::custom)?;
        if let Some((key, _)) = details.iter().find(|(key, _)| is_reserved_key(key)) {
            return Err(serde::de::Error::custom(format_args!(
                "AppErr detail key {key:?} is reserved"
            )));
        }
        let failure = failure.map(|(class, executed)| Failure { class, executed });
        if let Some(failure) = failure.filter(|failure| !failure.fits(status)) {
            return Err(serde::de::Error::custom(format_args!(
                "AppErr failure {failure:?} contradicts status {status}"
            )));
        }
        Ok(Self {
            message,
            status,
            code: code.map(Cow::Owned),
            retry_after_secs,
            details: details
                .into_iter()
                .map(|(key, value)| (Cow::Owned(key), value))
                .collect(),
            fields,
            failure,
            command: Default::default(),
        })
    }
}
