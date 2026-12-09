//! `cargo xtask db-outage` 的 Fly 仪表盘应用：账户、session 与认证记录在 `database.url`，首页卡片只读具名连接
//! `database.connections.reports`。冻结 reports 库时请求能过认证层走到卡片取数，卡片数多于并发上限 `WIDGET_LOAD_CONCURRENCY`。

use kxed::plugin::{Plugin, PluginDeclaration, PluginResult, PluginRun};
use kxed::plugins::livecell::fly::seaorm::{AccountTables, SeaOrmAccountService};
use kxed::plugins::livecell::fly::{
    DashboardContract, DashboardWidget, DashboardWidgets, Panel, ResourceError, WidgetData,
    WIDGET_LOAD_CONCURRENCY,
};
use kxed::plugins::livecell::sdui::{PageLanguage, Stat, StatWidget, Viewer};
use kxed::plugins::livecell::{
    FlyAccountPlugin, FlyDatabaseAccountPlugin, LivecellPlugin, LivecellRuntime,
};
use kxed::plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use kxed::plugins::seaorm::sea_orm_migration::prelude::*;
use kxed::plugins::seaorm::{async_trait, MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;
use std::sync::Arc;

const REPORTS: &str = "reports";
const CARDS: usize = WIDGET_LOAD_CONCURRENCY + 2;

fn account_tables() -> AccountTables {
    AccountTables::with_prefix("dashboard_account").expect("valid account table prefix")
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .config(ConfigLoader::new())
        .plugin(LivecellPlugin::new())
        .plugin(
            SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("fly_dashboard.migrations")),
        )
        .plugin(FlyAccountPlugin::seaorm(
            "/account",
            "/t/{tenant}",
            account_tables(),
        )?)
        .plugin(Reports)
        .run()
        .await
}

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        SeaOrmAccountService::migrations(account_tables())
    }
}

/// 具名连接要等 `SeaOrmPlugin` start 之后才有，`with_panels` 回调拿不到 AppState，所以 Panel 在排在账户 plugin 之后的这里注册。
struct Reports;

impl Plugin for Reports {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<FlyDatabaseAccountPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let app = AppCtx::new(ctx.app_state());
        let accounts = app.fly_accounts().map_err(|error| error.to_string())?;
        let reports = app.db_of(REPORTS).map_err(|error| error.to_string())?;
        let runtime = ctx.require_state::<LivecellRuntime>()?;
        Panel::new("reports", "/t/{tenant}", accounts)
            .tenant_parameter("tenant")
            .dashboard("/", move || Home(reports.clone()))
            .register(&runtime)
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}

struct Home(Arc<DatabaseConnection>);

impl DashboardContract for Home {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Reports".to_owned()
    }

    fn refresh_label(_page: &impl PageLanguage) -> Option<String> {
        Some("Refresh".to_owned())
    }

    fn widgets(&self) -> DashboardWidgets {
        (0..CARDS).fold(DashboardWidgets::new(), |widgets, index| {
            widgets.widget(Card {
                index,
                reports: self.0.clone(),
            })
        })
    }
}

/// 每块卡片对 reports 库发一条查询，读数是查询返回的行数。
struct Card {
    index: usize,
    reports: Arc<DatabaseConnection>,
}

impl DashboardWidget for Card {
    type Data = u64;
    type Widget = StatWidget;

    async fn load(&self, _viewer: &Viewer) -> Result<WidgetData<u64>, ResourceError> {
        let backend = self.reports.get_database_backend();
        let statement = Statement::from_string(backend, format!("SELECT {}", self.index));
        let rows = self.reports.query_all_raw(statement).await?;
        Ok(WidgetData::new(rows.len() as u64))
    }

    fn build(&self, rows: Option<&u64>) -> StatWidget {
        let card = StatWidget::make().heading(format!("Report {}", self.index).as_str());
        match rows {
            Some(rows) => card.stat(Stat::number("Rows", *rows as i64)),
            None => card,
        }
    }
}
