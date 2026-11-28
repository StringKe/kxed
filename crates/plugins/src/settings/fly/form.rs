//! 按 `SettingsGroup::FIELDS` 生成设置页表单，并把提交面换回设置组的 JSON：数字框提交的是文本，这里按字段类型解析。

use crate::settings::{SettingsField, SettingsFieldKind};
use kxed_livecell::fly::sdui::{NumberInput, Schema, Text, TextInput, Toggle};
use serde_json::{Map, Number, Value};

pub(super) fn schema(fields: &[SettingsField]) -> Schema {
    fields.iter().fold(Schema::new(), |schema, field| {
        let name = field.name();
        let required = !field.is_optional() && field.kind() != SettingsFieldKind::Bool;
        macro_rules! dress {
            ($input:expr) => {{
                let mut input = $input.label(text(field.label_catalog_key(), field.label()));
                if let Some(help) = field.help_catalog_key().map(Text::msg) {
                    input = input.helper_text(help);
                } else if let Some(help) = field.help_text() {
                    input = input.helper_text(help);
                }
                if required {
                    input = input.required();
                }
                schema.component(input)
            }};
        }
        match field.kind() {
            SettingsFieldKind::Bool => dress!(Toggle::make(name)),
            SettingsFieldKind::Integer => dress!(NumberInput::make(name).integer()),
            SettingsFieldKind::Float => dress!(NumberInput::make(name).step("any")),
            SettingsFieldKind::Text => dress!(TextInput::make(name)),
        }
    })
}

/// 有目录 key 时按页面语言取文案，否则原样显示 derive 上的字面文案。
pub(super) fn text(key: Option<&'static str>, literal: &'static str) -> Text {
    key.map_or(Text::literal(literal), Text::msg)
}

/// 字段级的错误：字段名与文案 key。
pub(super) type FieldErrors = Vec<(&'static str, &'static str)>;

/// 把提交面叠到读到的整组 JSON 上：`#[settings(skip)]` 的字段保持原值，表单字段按类型换成 JSON。
pub(super) fn merge(
    fields: &[SettingsField],
    loaded: &Value,
    submitted: &Value,
) -> Result<Value, FieldErrors> {
    let mut merged = match loaded {
        Value::Object(object) => object.clone(),
        _ => Map::new(),
    };
    let mut errors = Vec::new();
    for field in fields {
        let Some(raw) = submitted.get(field.name()) else {
            continue;
        };
        match convert(field, raw) {
            Ok(value) => {
                merged.insert(field.name().to_owned(), value);
            }
            Err(message) => errors.push((field.name(), message)),
        }
    }
    match errors.is_empty() {
        true => Ok(Value::Object(merged)),
        false => Err(errors),
    }
}

fn convert(field: &SettingsField, raw: &Value) -> Result<Value, &'static str> {
    let text = match raw {
        Value::String(text) => Some(text.trim()),
        Value::Null => Some(""),
        _ => None,
    };
    if field.is_optional() && text == Some("") {
        return Ok(Value::Null);
    }
    match field.kind() {
        SettingsFieldKind::Bool => Ok(Value::Bool(match raw {
            Value::Bool(on) => *on,
            Value::String(text) => matches!(text.as_str(), "true" | "on" | "1"),
            _ => false,
        })),
        SettingsFieldKind::Integer => match (raw, text) {
            (Value::Number(number), _) if number.is_i64() || number.is_u64() => Ok(raw.clone()),
            (_, Some(text)) => integer(text).ok_or("settings-invalid-integer"),
            _ => Err("settings-invalid-integer"),
        },
        SettingsFieldKind::Float => match (raw, text) {
            (Value::Number(_), _) => Ok(raw.clone()),
            (_, Some(text)) => text
                .parse::<f64>()
                .ok()
                .and_then(Number::from_f64)
                .map(Value::Number)
                .ok_or("settings-invalid-number"),
            _ => Err("settings-invalid-number"),
        },
        SettingsFieldKind::Text => Ok(match raw {
            Value::String(text) => Value::String(text.clone()),
            Value::Null => Value::String(String::new()),
            other => Value::String(other.to_string()),
        }),
    }
}

fn integer(text: &str) -> Option<Value> {
    if let Ok(signed) = text.parse::<i64>() {
        return Some(Value::from(signed));
    }
    text.parse::<u64>().ok().map(Value::from)
}

#[cfg(test)]
mod tests {
    use super::{merge, schema};
    use crate::settings::{SettingsField, SettingsFieldKind};
    use serde_json::json;

    const FIELDS: &[SettingsField] = &[
        SettingsField::new("trial_days", "Trial days", SettingsFieldKind::Integer),
        SettingsField::new("enabled", "Enabled", SettingsFieldKind::Bool),
        SettingsField::new("discount", "Discount", SettingsFieldKind::Float).optional(),
        SettingsField::new("prefix", "Prefix", SettingsFieldKind::Text),
    ];

    /// 每种字段类型各用一个控件渲染，数字框带上整数与任意小数的步进。
    #[test]
    fn each_field_kind_renders_its_own_control() {
        use kxed_livecell::fly::sdui::{ClosureCtx, SchemaComponent};

        let ctx = ClosureCtx::new("", None);
        let rendered = schema(FIELDS).render_schema(&ctx).into_string();
        for expected in [
            "kxed-toggle",
            r#"name="enabled""#,
            r#"name="trial_days""#,
            r#"step="1""#,
            r#"name="discount""#,
            r#"step="any""#,
            r#"name="prefix""#,
            r#"type="text"#,
        ] {
            assert!(
                rendered.contains(expected),
                "{expected} missing in {rendered}"
            );
        }
    }

    #[test]
    fn submitted_text_becomes_typed_json_and_skipped_keys_stay() {
        let loaded = json!({"trial_days": 14, "enabled": false, "discount": 0.5, "prefix": "INV", "plans": ["basic"]});
        let submitted =
            json!({"trial_days": " 30 ", "enabled": true, "discount": "", "prefix": "ORD"});
        let merged = merge(FIELDS, &loaded, &submitted).unwrap();
        assert_eq!(
            merged,
            json!({"trial_days": 30, "enabled": true, "discount": null, "prefix": "ORD", "plans": ["basic"]})
        );
    }

    #[test]
    fn numbers_that_do_not_parse_name_their_field() {
        let submitted = json!({"trial_days": "2.5", "discount": "half"});
        let errors = merge(FIELDS, &json!({}), &submitted).unwrap_err();
        assert_eq!(
            errors,
            [
                ("trial_days", "settings-invalid-integer"),
                ("discount", "settings-invalid-number")
            ]
        );
    }
}
