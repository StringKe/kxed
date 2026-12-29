use crate::fly::ResourceError;
use crate::sdui::schema::dehydrate::{get_path, set_path};
use crate::sdui::schema::derived::{FieldSet, covers};
use crate::sdui::schema::{ClosureCtx, IntoSchema};
use crate::sdui::{RenderOperation, Schema, Viewer};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

/// 审计载荷敏感字段默认脱敏占位文本。
pub const REDACTED_PLACEHOLDER: &str = "[REDACTED]";

/// 已按全应用统一的 actor id 类型转换的 `*_by_id` 列值；0、nil uuid 与空串表示没有登录用户。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuditActorId {
    Int(i64),
    Uuid([u8; 16]),
    Text(Arc<str>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditStamp {
    pub actor_type: Arc<str>,
    pub actor_id: AuditActorId,
}

/// Fly 不认识认证实现与 actor id 类型，由宿主把可信 viewer 换算成操作者。
/// 无法换算时返回错误，本次写入随之失败，不能回落为 system 或零值。
pub trait RecordAudit: Send + Sync + 'static {
    fn stamp(&self, viewer: &Viewer) -> Result<AuditStamp, ResourceError>;
}

/// 基于 `Schema` 中声明的敏感字段（`field.sensitive`，`SecretInput` 自动标记）对审计载荷自动脱敏。
/// 保留非敏感字段、缺失键与空值（`null` / `""`），将顶层、点号嵌套路径以及 Repeater/Builder 条目中
/// 所有非空敏感字段值替换为 [`REDACTED_PLACEHOLDER`]。
pub fn redact_sensitive_payload(schema: &Schema, payload: &Value) -> Value {
    redact_sensitive_payload_with(schema, payload, REDACTED_PLACEHOLDER)
}

/// 与 [`redact_sensitive_payload`] 相同，但允许调用方指定脱敏占位文本（例如 `"已隐藏"`）。
pub fn redact_sensitive_payload_with(schema: &Schema, payload: &Value, placeholder: &str) -> Value {
    if !payload.is_object() {
        return payload.clone();
    }
    let mut redacted = payload.clone();
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, payload, &viewer, RenderOperation::Direct, false);
    let mut fields = FieldSet::default();
    fields.source(schema.clone().into_schema());
    fields.include_hidden_containers();
    let entries = fields.entries(&ctx);

    let mut skipped: Vec<String> = Vec::new();
    for entry in entries {
        if skipped.iter().any(|prefix| covers(prefix, &entry.name)) {
            continue;
        }
        if !entry.field.sensitive {
            continue;
        }
        skipped.push(entry.name.clone());
        let should_redact = match get_path(&redacted, &entry.name) {
            None | Some(Value::Null) => false,
            Some(Value::String(text)) => !text.is_empty(),
            Some(_) => true,
        };
        if should_redact {
            set_path(
                &mut redacted,
                &entry.name,
                Value::String(placeholder.to_owned()),
            );
        }
    }
    redacted
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdui::{Repeater, SecretInput, Section, TextInput};
    use serde_json::json;

    #[test]
    fn redacts_secret_input_sensitive_and_nested_fields_while_keeping_plain_fields() {
        let schema = Schema::new()
            .component(TextInput::make("name"))
            .component(SecretInput::make("api_key"))
            .component(Section::make("安全设置").hidden().schema(
                Schema::new().component(TextInput::make("auth.webhook_secret").sensitive()),
            ))
            .component(
                Repeater::make("endpoints").schema(
                    Schema::new()
                        .component(TextInput::make("label"))
                        .component(SecretInput::make("token")),
                ),
            );

        let payload = json!({
            "name": "sg-edge-01",
            "api_key": "sk_live_secret_123",
            "auth": {
                "webhook_secret": "whsec_456",
                "mode": "hmac"
            },
            "endpoints": [
                {"label": "primary", "token": "tok_a"},
                {"label": "backup", "token": ""},
                {"label": "readonly", "token": null}
            ],
            "extra": 42
        });

        let sanitized = redact_sensitive_payload(&schema, &payload);
        assert_eq!(sanitized["name"], "sg-edge-01");
        assert_eq!(sanitized["api_key"], REDACTED_PLACEHOLDER);
        assert_eq!(sanitized["auth"]["webhook_secret"], REDACTED_PLACEHOLDER);
        assert_eq!(sanitized["auth"]["mode"], "hmac");
        assert_eq!(sanitized["endpoints"][0]["label"], "primary");
        assert_eq!(sanitized["endpoints"][0]["token"], REDACTED_PLACEHOLDER);
        assert_eq!(sanitized["endpoints"][1]["token"], "");
        assert_eq!(sanitized["endpoints"][2]["token"], Value::Null);
        assert_eq!(sanitized["extra"], 42);
    }

    #[test]
    fn missing_sensitive_keys_are_not_inserted_and_custom_placeholder_works() {
        let schema = Schema::new()
            .component(SecretInput::make("api_key"))
            .component(SecretInput::make("optional_secret"));

        let payload = json!({
            "api_key": "top-secret"
        });

        let sanitized = redact_sensitive_payload_with(&schema, &payload, "已隐藏");
        assert_eq!(sanitized["api_key"], "已隐藏");
        assert!(sanitized.get("optional_secret").is_none());
    }

    #[test]
    fn non_object_payload_is_returned_unchanged() {
        let schema = Schema::new().component(SecretInput::make("api_key"));
        assert_eq!(redact_sensitive_payload(&schema, &Value::Null), Value::Null);
        assert_eq!(
            redact_sensitive_payload(&schema, &json!(["a", "b"])),
            json!(["a", "b"])
        );
    }
}
