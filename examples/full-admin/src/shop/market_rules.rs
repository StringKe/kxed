//! 分市场配送与税费规则：演示 `PageContract` 自定义页面的共享内存配置与落地价预览计算。
//! 服务每次重启回到默认值，所有四个后台布局共用同一份规则与乐观锁版本。

use super::{iso, now, CURRENCY};
use crate::admin::page::{int, number, text};
use kxed::plugins::livecell::fly::ResourceError;
use kxed::serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const MARKETS: [(&str, &str, &str); 3] = [
    ("cn", "中国大陆", "华东中心仓"),
    ("sea", "东南亚", "新加坡集运仓"),
    ("eu", "欧洲站", "法兰克福保税仓"),
];

#[derive(Clone, Debug)]
pub struct MarketRule {
    pub market: String,
    pub label: String,
    pub warehouse: String,
    pub free_shipping_yuan: f64,
    pub tax_rate_percent: f64,
    pub dispatch_hours: i64,
    pub allow_cod: bool,
    pub promo_banner: String,
    pub preview_batch: i64,
    pub lock_version: i64,
    pub updated_at: String,
}

impl MarketRule {
    pub fn to_form_value(&self) -> Value {
        json!({
            "free_shipping_yuan": self.free_shipping_yuan,
            "tax_rate_percent": self.tax_rate_percent,
            "dispatch_hours": self.dispatch_hours,
            "allow_cod": self.allow_cod,
            "promo_banner": self.promo_banner,
            "lock_version": self.lock_version,
        })
    }

    pub fn summary_value(&self) -> Value {
        json!({
            "market": format!("{}（{}）", self.label, self.warehouse),
            "threshold": format!("{CURRENCY}{:.2}", self.free_shipping_yuan),
            "tax_rate": format!("{:.1}%", self.tax_rate_percent),
            "version": format!("v{}", self.lock_version),
            "batch": format!("第 {} 批", self.preview_batch),
            "updated_at": self.updated_at.get(..16).unwrap_or(&self.updated_at).replace('T', " "),
        })
    }
}

#[derive(Clone)]
pub struct MarketRuleStore {
    rules: Arc<Mutex<BTreeMap<String, MarketRule>>>,
}

impl Default for MarketRuleStore {
    fn default() -> Self {
        Self::new()
    }
}

impl MarketRuleStore {
    pub fn new() -> Self {
        let stamp = iso(&now());
        let defaults = [
            (
                "cn",
                "中国大陆",
                "华东中心仓",
                99.0,
                0.0,
                24,
                true,
                "满 ¥99 包邮，现货 24 小时发出",
            ),
            (
                "sea",
                "东南亚",
                "新加坡集运仓",
                199.0,
                8.0,
                48,
                true,
                "满 ¥199 免跨境运费，预计 48 小时揽收",
            ),
            (
                "eu",
                "欧洲站",
                "法兰克福保税仓",
                299.0,
                19.0,
                72,
                false,
                "满 ¥299 包邮含清关，预计 72 小时发出",
            ),
        ];
        let mut map = BTreeMap::new();
        for (market, label, warehouse, free_shipping, tax_rate, hours, cod, banner) in defaults {
            map.insert(
                market.to_owned(),
                MarketRule {
                    market: market.to_owned(),
                    label: label.to_owned(),
                    warehouse: warehouse.to_owned(),
                    free_shipping_yuan: free_shipping,
                    tax_rate_percent: tax_rate,
                    dispatch_hours: hours,
                    allow_cod: cod,
                    promo_banner: banner.to_owned(),
                    preview_batch: 1,
                    lock_version: 1,
                    updated_at: stamp.clone(),
                },
            );
        }
        Self {
            rules: Arc::new(Mutex::new(map)),
        }
    }

    pub fn rule(&self, market: &str) -> MarketRule {
        let map = self.rules.lock().expect("market rules lock");
        map.get(market)
            .or_else(|| map.get("cn"))
            .cloned()
            .expect("default cn market exists")
    }

    pub fn save(&self, market: &str, data: &Value) -> Result<MarketRule, ResourceError> {
        let free_shipping = number(data, "free_shipping_yuan");
        if !free_shipping.is_finite() || free_shipping < 0.0 {
            return Err(ResourceError::validation(
                "free_shipping_yuan",
                "包邮门槛不能小于 0",
            ));
        }
        let tax_rate = number(data, "tax_rate_percent");
        if !tax_rate.is_finite() || !(0.0..=40.0).contains(&tax_rate) {
            return Err(ResourceError::validation(
                "tax_rate_percent",
                "当前渠道税率须在 0% 到 40% 之间",
            ));
        }
        let dispatch_hours = int(data, "dispatch_hours");
        if !(1..=168).contains(&dispatch_hours) {
            return Err(ResourceError::validation(
                "dispatch_hours",
                "承诺发货时效须在 1 到 168 小时之间",
            ));
        }
        let promo_banner = text(data, "promo_banner");
        if promo_banner.is_empty() {
            return Err(ResourceError::validation(
                "promo_banner",
                "请填写市场活动公告",
            ));
        }
        let allow_cod = data
            .get("allow_cod")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let expected_version = data.get("lock_version").and_then(Value::as_i64);

        let mut map = self.rules.lock().expect("market rules lock");
        let rule = map
            .get_mut(market)
            .ok_or_else(|| ResourceError::not_found("目标市场不存在"))?;
        if expected_version != Some(rule.lock_version) {
            return Err(ResourceError::version_conflict());
        }
        rule.free_shipping_yuan = (free_shipping * 100.0).round() / 100.0;
        rule.tax_rate_percent = (tax_rate * 10.0).round() / 10.0;
        rule.dispatch_hours = dispatch_hours;
        rule.allow_cod = allow_cod;
        rule.promo_banner = promo_banner;
        rule.lock_version += 1;
        rule.updated_at = iso(&now());
        Ok(rule.clone())
    }

    pub fn refresh_preview(&self, market: &str) -> Result<MarketRule, ResourceError> {
        let mut map = self.rules.lock().expect("market rules lock");
        let rule = map
            .get_mut(market)
            .ok_or_else(|| ResourceError::not_found("目标市场不存在"))?;
        rule.preview_batch += 1;
        rule.updated_at = iso(&now());
        Ok(rule.clone())
    }

    pub fn sync_notice(&self, notice: &str) -> Result<(), ResourceError> {
        let trimmed = notice.trim();
        if trimmed.chars().count() < 4 {
            return Err(ResourceError::validation(
                "notice",
                "公告内容至少需要 4 个字",
            ));
        }
        let stamp = iso(&now());
        let mut map = self.rules.lock().expect("market rules lock");
        for rule in map.values_mut() {
            rule.promo_banner = trimmed.to_owned();
            rule.lock_version += 1;
            rule.preview_batch += 1;
            rule.updated_at = stamp.clone();
        }
        Ok(())
    }

    pub fn preview_rows(&self, market: &str, products: &[Value]) -> Vec<Value> {
        let rule = self.rule(market);
        let multiplier = 1.0 + rule.tax_rate_percent / 100.0;
        products
            .iter()
            .map(|product| {
                let base_price = product["price_min"].as_f64().unwrap_or_default();
                let landed = (base_price * multiplier * 100.0).round() / 100.0;
                let shipping = if base_price >= rule.free_shipping_yuan {
                    "包邮"
                } else {
                    "按单计费"
                };
                json!({
                    "id": format!("{}-{}", rule.market, product["id"]),
                    "code": product["code"],
                    "name": product["name"],
                    "category": product["category"],
                    "base_price": base_price,
                    "landed_price": landed,
                    "shipping": shipping,
                    "dispatch": format!("{} 小时内", rule.dispatch_hours),
                    "batch": format!("第 {} 批", rule.preview_batch),
                })
            })
            .collect()
    }
}
