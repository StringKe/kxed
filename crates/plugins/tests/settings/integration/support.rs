use kxed_plugins::settings::{SettingsGroup, SettingsPlugin};
use serde::{Deserialize, Serialize};

#[path = "../../common/settings_harness.rs"]
mod settings_harness;

pub use settings_harness::{
    assert_missing_audit_table, audited, command_process, reset, seaorm, serving, sqlite,
    start_error, until_async,
};

const SUITE: &str = "settings";

pub fn declared() -> SettingsPlugin {
    SettingsPlugin::new()
}

/// 测试共用的设置组：`trial_days` 缺省 14，`plans` 不在设置页上。
#[derive(SettingsGroup, Serialize, Deserialize, Clone, Debug, PartialEq)]
#[settings(label = "Billing")]
pub struct Billing {
    #[settings(label = "Trial days")]
    pub trial_days: u32,
    pub invoice_prefix: String,
    pub discount: Option<f64>,
    pub enabled: bool,
    #[settings(skip)]
    pub plans: Vec<String>,
}

impl Default for Billing {
    fn default() -> Self {
        Self {
            trial_days: 14,
            invoice_prefix: "INV".to_owned(),
            discount: None,
            enabled: false,
            plans: vec!["basic".to_owned()],
        }
    }
}
