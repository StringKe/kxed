use kxed_core::garde::Report;
use kxed_core::{validation_error, AppErr, ValidationRejection};
use serde::Serialize;
use std::collections::BTreeMap;

/// 一步式表单校验回显助手：按字段名聚合错误消息，可直接序列化传入模板上下文。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct TemplateFormErrors {
    fields: BTreeMap<String, Vec<String>>,
}

impl TemplateFormErrors {
    /// 从 `garde::Report` 构造字段错误集合，字段路径与文案规则与 `kxed_core::validation_error` 一致。
    pub fn from_validation(report: &Report) -> Self {
        let error = validation_error(report);
        Self::from_app_err(&error)
    }

    /// 从带字段错误的 [`AppErr`] 聚合表单回显错误。
    pub fn from_app_err(error: &AppErr) -> Self {
        let mut fields: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (field, message) in error.field_errors() {
            fields
                .entry(field.clone())
                .or_default()
                .push(message.clone());
        }
        Self { fields }
    }

    /// 从 `Valid<Form<T>>` 等产生的 [`ValidationRejection`] 聚合表单回显错误。
    pub fn from_rejection(rejection: &ValidationRejection) -> Self {
        Self::from_app_err(rejection.app_err())
    }

    /// 返回指定字段的第一条校验错误文案。
    pub fn first(&self, field: &str) -> Option<&str> {
        self.fields
            .get(field)
            .and_then(|messages| messages.first())
            .map(String::as_str)
    }

    /// 判断指定字段是否存在至少一条校验错误。
    pub fn has(&self, field: &str) -> bool {
        self.fields
            .get(field)
            .is_some_and(|messages| !messages.is_empty())
    }

    /// 返回指定字段的全部校验错误列表。
    pub fn get(&self, field: &str) -> Option<&[String]> {
        self.fields.get(field).map(Vec::as_slice)
    }

    /// 判断是否不含任何字段错误。
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// 以只读引用暴露底层按字段名排序的映射。
    pub fn as_map(&self) -> &BTreeMap<String, Vec<String>> {
        &self.fields
    }
}

#[cfg(test)]
mod tests {
    use super::TemplateFormErrors;
    use kxed_core::garde::Validate;

    #[derive(Validate)]
    struct SignupForm {
        #[garde(length(min = 3))]
        username: String,
        #[garde(length(min = 8))]
        password: String,
    }

    #[test]
    fn from_validation_aggregates_errors_and_exposes_helpers() {
        let form = SignupForm {
            username: "ab".to_owned(),
            password: "123".to_owned(),
        };
        let report = form.validate().expect_err("invalid form");
        let errors = TemplateFormErrors::from_validation(&report);
        assert!(!errors.is_empty());
        assert!(errors.has("username"));
        assert!(errors.has("password"));
        assert!(!errors.has("email"));
        assert!(errors.first("username").is_some());
        assert!(errors.first("email").is_none());

        let json = serde_json::to_value(&errors).expect("serialize");
        assert!(json["username"].is_array());
        assert!(json["password"].is_array());

        let valid = SignupForm {
            username: "alice".to_owned(),
            password: "longenough".to_owned(),
        };
        assert!(valid.validate().is_ok());
        assert!(TemplateFormErrors::default().is_empty());
    }
}
