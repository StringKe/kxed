//! 根路径的运维 Panel：租户目录、队列、死信、请求记录与订单设置页。设置页要应用的 `AppCtx` 才能构造，`with_panels` 回调拿不到 AppState，所以整个 Panel 在这个排在账户 plugin 之后的 plugin 里注册。

use crate::i18n::MESSAGES;
use crate::settings::OrderSettings;
use crate::tenants::Tenants;
use kxed::plugin::{Plugin, PluginDeclaration, PluginResult, PluginRun};
use kxed::plugins::livecell::fly::account::OperatorsError;
use kxed::plugins::livecell::fly::ops::{
    DeadLettersResource, QueueAdmin, QueuesResource, RequestLog, RequestsResource,
};
use kxed::plugins::livecell::fly::{into_resource_error, Label, Panel};
use kxed::plugins::livecell::sdui::Brand;
use kxed::plugins::livecell::{FlyDatabaseAccountPlugin, LivecellRuntime, Viewer};
use kxed::plugins::settings::{SettingsPage, SettingsPlugin};
use kxed::prelude::*;
use std::sync::Arc;

const ORDER_SETTINGS: &str = "/settings/orders";

pub struct OpsPanel;

impl Plugin for OpsPanel {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<FlyDatabaseAccountPlugin>();
        dependencies.require::<SettingsPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let app = AppCtx::new(ctx.app_state());
        let accounts = app.fly_accounts().map_err(|error| error.to_string())?;
        let db = app.db().map_err(|error| error.to_string())?;
        let runtime = ctx.require_state::<LivecellRuntime>()?;
        let operators = accounts
            .operators()
            .cloned()
            .ok_or("call with_operators on the account plugin")?;
        let roles = accounts.clone();
        let role_of = move |viewer: Viewer| {
            let accounts = roles.clone();
            async move {
                accounts
                    .member_role_of(&viewer)
                    .await
                    .map_err(into_resource_error)
            }
        };
        let failed = |error: OperatorsError| error.to_string();
        // 队列、死信与请求记录页与设置页同一套运维范围；请求记录只在 InspectPlugin 记录时（debug 构建缺省开启）才有数据面。
        let admin = Arc::clone(&*ctx.require_state::<Arc<dyn QueueAdmin>>()?);
        let queues = QueuesResource::new(admin.clone(), operators.clone(), role_of.clone())
            .map_err(failed)?;
        let dead_letters =
            DeadLettersResource::new(operators.clone(), role_of.clone()).map_err(failed)?;
        let requests = match ctx.app_state().get::<Arc<dyn RequestLog>>() {
            Some(_) => Some(RequestsResource::new(operators.clone()).map_err(failed)?),
            None => None,
        };
        let settings = SettingsPage::<OrderSettings>::new(app, operators, role_of)
            .map_err(|error| error.to_string())?;
        let gate = settings.clone();
        // 运维 Panel 挂在根路径，租户目录就是它的列表页；没有上一级，无权账户的出口是账户页。
        Panel::new("ops", "/", accounts.clone())
            .brand(Brand::make(MESSAGES.label("ops-brand")).logo_image(crate::brand::LOGO_MARK, ""))
            .resource(Tenants::new((*db).clone(), accounts))
            .group(
                Label::new(|page| MESSAGES.text(page, "nav-ops")),
                |mut panel| {
                    panel = panel.resource(queues).resource(dead_letters);
                    if let Some(requests) = requests {
                        panel = panel.resource(requests);
                    }
                    panel
                },
            )
            .authorized_page(
                ORDER_SETTINGS,
                Label::new(|page| MESSAGES.text(page, "order-settings"))
                    .icon(crate::icons::svg("settings")),
                move || settings.clone(),
                move |viewer| gate.allows(viewer),
            )
            .register(&runtime)
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}
