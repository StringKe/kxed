//! 运维在设置页调整的订单开票规则，整组带版本存进 `kxed_settings`。示例自身不开票，开票等业务代码用 `ctx.settings::<OrderSettings>()` 读取。

use kxed::plugins::settings::SettingsGroup;
use kxed::prelude::*;

#[derive(SettingsGroup, Serialize, Deserialize, Debug, Clone, PartialEq)]
#[settings(name = "orders", label = "Order settings")]
pub struct OrderSettings {
    #[settings(
        label = "Invoice number prefix",
        help = "Printed before the number on invoices issued for orders"
    )]
    pub invoice_prefix: String,
    #[settings(
        label = "Payment terms (days)",
        help = "Days a customer has to pay an invoice"
    )]
    pub payment_terms_days: u32,
    #[settings(
        label = "Late fee (%)",
        help = "Charged on overdue invoices; leave empty for none"
    )]
    pub late_fee_percent: Option<f64>,
    #[settings(
        label = "Amounts include tax",
        help = "Order amounts are entered with tax included"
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
