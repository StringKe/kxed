//! 根路径的运维 Panel：租户目录、队列、死信、请求记录与订单设置页。

use crate::i18n::MESSAGES;
use crate::settings::OrderSettings;
use crate::tenants::Tenants;
use kxed::plugin::{Plugin, PluginDeclaration, PluginResult, PluginRun};
use kxed::plugins::livecell::fly::ops::{
    DeadLettersResource, QueueAdmin, QueuesResource, RequestLog, RequestsResource,
};
use kxed::plugins::livecell::fly::{Label, Panel};
use kxed::plugins::livecell::sdui::Brand;
use kxed::plugins::livecell::{FlyDatabaseAccountPlugin, LivecellRuntime};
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
        let admin = Arc::clone(&*ctx.require_state::<Arc<dyn QueueAdmin>>()?);
        let queues = QueuesResource::new(admin);
        let dead_letters = DeadLettersResource::new();
        let requests = ctx
            .app_state()
            .get::<Arc<dyn RequestLog>>()
            .map(|_| RequestsResource::new());
        let settings = SettingsPage::<OrderSettings>::new(app);
        let gate = settings.clone();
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
