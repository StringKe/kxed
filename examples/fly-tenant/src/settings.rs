//! 运维在设置页调整的订单开票规则，整组带版本存进 `kxed_settings`。示例自身不开票，开票等业务代码用 `ctx.settings::<OrderSettings>()` 读取。
//! 取值范围写在反序列化里：设置页保存前按同一份反序列化检查，超出范围时整组不保存并提示逐项检查。

use kxed::plugins::settings::SettingsGroup;
use kxed::prelude::*;
use kxed::serde::de::{Deserializer, Error as _};

const MAX_PAYMENT_TERMS_DAYS: u32 = 365;
const MAX_LATE_FEE_PERCENT: f64 = 100.0;

#[derive(SettingsGroup, Serialize, Deserialize, Debug, Clone, PartialEq)]
#[settings(name = "orders", label_key = "order-settings")]
pub struct OrderSettings {
    #[settings(
        label_key = "order-settings-invoice-prefix",
        help_key = "order-settings-invoice-prefix-help"
    )]
    pub invoice_prefix: String,
    #[settings(
        label_key = "order-settings-payment-terms",
        help_key = "order-settings-payment-terms-help"
    )]
    #[serde(deserialize_with = "payment_terms_days")]
    pub payment_terms_days: u32,
    #[settings(
        label_key = "order-settings-late-fee",
        help_key = "order-settings-late-fee-help"
    )]
    #[serde(deserialize_with = "late_fee_percent")]
    pub late_fee_percent: Option<f64>,
    #[settings(
        label_key = "order-settings-tax-included",
        help_key = "order-settings-tax-included-help"
    )]
    pub amounts_include_tax: bool,
}

/// 没有保存过时页面显示这组值。
impl Default for OrderSettings {
    fn default() -> Self {
        Self {
            invoice_prefix: "INV".to_owned(),
            payment_terms_days: 30,
            late_fee_percent: None,
            amounts_include_tax: true,
        }
    }
}

fn payment_terms_days<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    let days = u32::deserialize(deserializer)?;
    if days > MAX_PAYMENT_TERMS_DAYS {
        return Err(D::Error::custom(format!(
            "payment terms must be 0 to {MAX_PAYMENT_TERMS_DAYS} days"
        )));
    }
    Ok(days)
}

fn late_fee_percent<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f64>, D::Error> {
    let percent = Option::<f64>::deserialize(deserializer)?;
    if percent.is_some_and(|percent| !(0.0..=MAX_LATE_FEE_PERCENT).contains(&percent)) {
        return Err(D::Error::custom(format!(
            "the late fee must be 0 to {MAX_LATE_FEE_PERCENT} percent"
        )));
    }
    Ok(percent)
}

#[cfg(test)]
mod tests {
    use super::OrderSettings;
    use kxed::serde_json::{self, json, Value};

    fn parse(field: &str, value: Value) -> Result<OrderSettings, serde_json::Error> {
        let mut settings = serde_json::to_value(OrderSettings::default()).unwrap();
        settings[field] = value;
        serde_json::from_value(settings)
    }

    #[test]
    fn payment_terms_and_late_fee_stay_within_their_ranges() {
        for (field, value) in [
            ("payment_terms_days", json!(0)),
            ("payment_terms_days", json!(365)),
            ("late_fee_percent", json!(null)),
            ("late_fee_percent", json!(0)),
            ("late_fee_percent", json!(1.5)),
            ("late_fee_percent", json!(100)),
        ] {
            parse(field, value.clone())
                .unwrap_or_else(|error| panic!("{field} = {value}: {error}"));
        }
        for (field, value) in [
            ("payment_terms_days", json!(366)),
            ("payment_terms_days", json!(9999)),
            ("payment_terms_days", json!(-1)),
            ("late_fee_percent", json!(-3)),
            ("late_fee_percent", json!(100.5)),
        ] {
            assert!(
                parse(field, value.clone()).is_err(),
                "{field} = {value} must be rejected"
            );
        }
    }
}
