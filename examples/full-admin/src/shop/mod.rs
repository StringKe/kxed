//! 店铺的数据访问。页面与 Resource 只调用这里的方法，组件树里不写 SQL。
//! 示例只有一个店铺租户，数据不分租户存放；谁能进后台由 `Members` 按成员资格判定。

pub mod catalog;
pub mod clock;
pub mod customers;
pub mod entity;
pub mod market_rules;
pub mod orders;
pub mod settings;
pub mod stats;
pub mod stock;

pub use clock::{iso, now};
use kxed::plugins::livecell::fly::{into_resource_error, ResourceError};
use kxed::plugins::livecell::{FlyAccounts, LivecellRuntime, Viewer};
use kxed::plugins::seaorm::audit::DateTimeUtc;
use kxed::plugins::seaorm::sea_orm::DatabaseConnection;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

pub type Db = DatabaseConnection;

/// 金额符号：列表、详情、指标卡与 `NumberFormatter` 共用，统一写成 `¥1,234.00`。
pub const CURRENCY: &str = "¥";

/// 唯一的店铺租户与演示账号。
pub const TENANT: &str = "shop";
pub const TENANT_NAME: &str = "星河数码旗舰店";
pub const DEMO_USERNAME: &str = "demo";
pub const DEMO_PASSWORD: &str = "kxed-demo-2026";

#[derive(Clone)]
pub struct Shop {
    db: Db,
    low_stock_default: Arc<AtomicI64>,
    market_rules: market_rules::MarketRuleStore,
    live: Option<LivecellRuntime>,
}

impl Shop {
    pub fn new(db: Db) -> Self {
        Self {
            db,
            low_stock_default: Arc::new(AtomicI64::new(settings::defaults().low_stock_default)),
            market_rules: market_rules::MarketRuleStore::new(),
            live: None,
        }
    }

    /// 写入订单后经它向在线后台页面发变化信号；测试里不接 Livecell 时不推送。
    pub fn with_live(mut self, live: LivecellRuntime) -> Self {
        self.live = Some(live);
        self
    }

    pub(crate) fn live(&self) -> Option<&LivecellRuntime> {
        self.live.as_ref()
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    pub fn market_rules(&self) -> &market_rules::MarketRuleStore {
        &self.market_rules
    }

    pub fn low_stock_default(&self) -> i64 {
        self.low_stock_default.load(Ordering::Relaxed)
    }

    pub(crate) fn remember_low_stock_default(&self, value: i64) {
        self.low_stock_default.store(value, Ordering::Relaxed);
    }
}

/// 进后台的准入：viewer 在店铺租户里有角色。每次调用都重读成员表，移出店铺立即生效。
#[derive(Clone)]
pub struct Members(Arc<FlyAccounts>);

impl Members {
    pub fn new(accounts: Arc<FlyAccounts>) -> Self {
        Self(accounts)
    }

    pub async fn admits(&self, viewer: &Viewer) -> Result<bool, ResourceError> {
        let role = self
            .0
            .member_role_of(viewer)
            .await
            .map_err(into_resource_error)?;
        Ok(role.is_some() && viewer.tenant() == Some(TENANT))
    }

    /// 操作记录里写的操作人：账户的显示名，取不到时写「店员」。
    pub async fn actor(&self, viewer: &Viewer) -> String {
        let Ok(actor) = self.0.actor_of(viewer).await else {
            return "店员".to_owned();
        };
        let found = match self.0.admin() {
            Ok(admin) => admin.find_by_id(actor.id()).await.ok().flatten(),
            Err(_) => None,
        };
        found.map_or_else(|| "店员".to_owned(), |account| account.display_name)
    }
}

/// 分转元，给 `NumberColumn::currency` 这类按元格式化的组件。
pub fn yuan(cents: i64) -> f64 {
    cents as f64 / 100.0
}

/// 页面输入的元转分，四舍五入到分。
pub fn cents(yuan: f64) -> i64 {
    (yuan * 100.0).round() as i64
}

pub fn iso_opt(time: &Option<DateTimeUtc>) -> Option<String> {
    time.as_ref().map(iso)
}

pub fn split_list(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn failed(message: &str) -> ResourceError {
    ResourceError::invalid(message.to_owned())
}
