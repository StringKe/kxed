//! 市场规则：演示 `PageContract` 一等公民自定义页面与可组合积木。
//! 顶部 `PageTabs` 按市场切换（`?market=`），中部为摘要 `Infolist` 与带乐观锁的平铺 `FlyForm`，
//! 页头挂 Popconfirm 与 Modal 动作，下方 `FlyTable` 实时展示按当前市场规则重算的商品落地价。

use super::icons;
use super::page::{PageCtx, field, text};
use crate::shop::CURRENCY;
use crate::shop::market_rules::{MARKETS, MarketRule};
use kxed::plugins::livecell::fly::{
    FlyForm, FlyFormRender, FlyTable, PageBody, PageContract, PageState, PageTabItem, PageTabs,
    ResourceAction, ResourceError,
};
use kxed::plugins::livecell::sdui::{
    Badge, BadgeColumn, Color, ComponentEvent, EventCtx, Infolist, MemoryRecords, Modal, MountCtx,
    NumberColumn, NumberInput, PageLanguage, PreEscaped, RouteSkeleton, Schema, SchemaNode,
    Section, Table, TableQuery, TextColumn, TextEntry, TextInput, Toggle, Viewer,
};
use kxed::serde_json::Value;

pub const PATH: &str = "/market-rules";

pub struct MarketRules {
    ctx: PageCtx,
    tabs: PageTabs,
    form: FlyForm,
    preview: FlyTable,
    rule: MarketRule,
    products: Vec<Value>,
}

impl MarketRules {
    pub fn new(ctx: PageCtx) -> Self {
        let items = MARKETS.iter().map(|(slug, label, _)| {
            let item = PageTabItem::new(*slug, *label);
            if *slug == "cn" {
                item.badge("主力")
            } else {
                item
            }
        });
        let tabs = PageTabs::new(items)
            .query_key("market")
            .reset_query_keys(["market_preview_page"]);
        let preview = FlyTable::new("market_preview", MemoryRecords::new([]), |state| {
            Table::make(state)
                .searchable()
                .search_placeholder("商品名称或编码")
                .column(
                    TextColumn::make("name")
                        .label("商品")
                        .description_below(field("code")),
                )
                .column(TextColumn::make("category").label("类目"))
                .column(
                    NumberColumn::make("base_price")
                        .label("基准价")
                        .currency(CURRENCY)
                        .align_end(),
                )
                .column(
                    NumberColumn::make("landed_price")
                        .label("含税预估价")
                        .currency(CURRENCY)
                        .sortable()
                        .align_end(),
                )
                .column(
                    BadgeColumn::make("shipping")
                        .label("运费政策")
                        .color_for("包邮", Color::Success)
                        .color_for("按单计费", Color::Gray),
                )
                .column(TextColumn::make("dispatch").label("发货时效"))
                .column(TextColumn::make("batch").label("预览批次"))
        })
        .defaults(TableQuery::new().with_per_page(5))
        .empty_heading("暂无商品预览")
        .empty_description("当前市场下还没有可参与试算的商品。");
        let rule = ctx.shop.market_rules().rule("cn");
        Self {
            ctx,
            tabs,
            form: FlyForm::new()
                .version_field("lock_version")
                .success_notification("市场规则已保存，商品落地价预览已更新"),
            preview,
            rule,
            products: Vec::new(),
        }
    }

    fn schema() -> Schema {
        Schema::new()
            .component(
                Section::make("配送与税费")
                    .description("控制该市场的包邮门槛、预估税率与发货承诺")
                    .columns(2u8)
                    .schema(
                        Schema::new()
                            .component(
                                NumberInput::make("free_shipping_yuan")
                                    .label("满额包邮门槛")
                                    .prefix(CURRENCY)
                                    .min("0")
                                    .step("0.01")
                                    .required(),
                            )
                            .component(
                                NumberInput::make("tax_rate_percent")
                                    .label("渠道税率")
                                    .suffix("%")
                                    .min("0")
                                    .max("50")
                                    .step("0.5")
                                    .helper_text("服务端复核上限 40%，填 45 可验证字段报错回显")
                                    .required(),
                            )
                            .component(
                                NumberInput::make("dispatch_hours")
                                    .label("承诺发货时效")
                                    .suffix("小时")
                                    .integer()
                                    .min("1")
                                    .max("168")
                                    .required(),
                            )
                            .component(Toggle::make("allow_cod").label("支持货到付款")),
                    ),
            )
            .component(
                Section::make("前台展示")
                    .description("展示在对应市场店铺页与结算提示中")
                    .schema(
                        Schema::new().component(
                            TextInput::make("promo_banner")
                                .label("市场活动公告")
                                .placeholder("例如 满 ¥99 包邮，现货 24 小时发出")
                                .required(),
                        ),
                    ),
            )
    }

    fn active_market(&self) -> String {
        self.tabs.active_slug().unwrap_or("cn").to_owned()
    }

    fn preview_source(&self, market: &str) -> MemoryRecords {
        let rows = self
            .ctx
            .shop
            .market_rules()
            .preview_rows(market, &self.products);
        MemoryRecords::new(rows).searchable(["name", "code"])
    }

    fn summary_infolist(&self) -> Infolist {
        Infolist::make(self.rule.summary_value())
            .columns(4u8)
            .entry(TextEntry::make("market").label("当前市场与履约仓"))
            .entry(TextEntry::make("threshold").label("生效包邮门槛"))
            .entry(TextEntry::make("tax_rate").label("生效渠道税率"))
            .entry(TextEntry::make("batch").label("当前预览批次"))
    }
}

impl PageContract for MarketRules {
    fn route() -> &'static str {
        PATH
    }

    fn localized_label(_page: &impl PageLanguage) -> String {
        "市场规则".to_owned()
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(icons::svg("truck"))
    }

    fn description(_page: &impl PageLanguage) -> Option<String> {
        Some(
            "按销售市场配置包邮门槛、税率与发货时效，保存或刷新后下方商品落地价预览同步重算"
                .to_owned(),
        )
    }

    fn skeleton() -> Option<RouteSkeleton> {
        let form = Self::schema();
        Some(RouteSkeleton::form_with_tabs(MARKETS.len(), &form))
    }

    fn header_status(&self, _ctx: &kxed::plugins::livecell::RenderCtx<'_>) -> Option<SchemaNode> {
        Some(SchemaNode::component(
            Badge::make(format!("规则 v{}", self.rule.lock_version)).color(Color::Info),
        ))
    }

    fn header_meta(&self, _page: &impl PageLanguage) -> Vec<String> {
        let updated = &self.rule.updated_at;
        let stamp = updated.get(..16).unwrap_or(updated).replace('T', " ");
        vec![format!("更新时间 {stamp}")]
    }

    async fn allows(&self, viewer: &Viewer) -> Result<bool, ResourceError> {
        self.ctx.members.admits(viewer).await
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::page("refresh_preview")
                .configure(|action| action.label("立即刷新预览"))
                .popconfirm("立即按当前规则重算该市场的商品落地价预览？")
                .confirm_color(Color::Primary)
                .success_notification("商品落地价预览已刷新"),
            ResourceAction::page("sync_notice")
                .configure(|action| {
                    action.label("同步全站公告").modal(
                        Modal::make("同步公告到全部市场")
                            .schema(
                                Schema::new().component(
                                    TextInput::make("notice")
                                        .label("统一活动公告")
                                        .placeholder("例如 全场满额包邮，现货次日达")
                                        .required(),
                                ),
                            )
                            .submit_label("同步公告"),
                    )
                })
                .success_notification("已将活动公告同步到全部市场"),
        ]
    }

    async fn authorize_action(
        &self,
        viewer: &Viewer,
        _action: &str,
    ) -> Result<bool, ResourceError> {
        self.ctx.members.admits(viewer).await
    }

    async fn run_action(
        &mut self,
        action: &str,
        data: &Value,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        let market = self.active_market();
        match action {
            "refresh_preview" => {
                self.rule = self.ctx.shop.market_rules().refresh_preview(&market)?;
            }
            "sync_notice" => {
                self.ctx
                    .shop
                    .market_rules()
                    .sync_notice(&text(data, "notice"))?;
                self.rule = self.ctx.shop.market_rules().rule(&market);
            }
            _ => return Err(ResourceError::not_found("未知的页面动作")),
        }
        self.form
            .reload(ctx, &Self::schema(), self.rule.to_form_value())
            .await?;
        let source = self.preview_source(&market);
        self.preview.reload_with_source(source, ctx).await
    }

    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> Result<(), ResourceError> {
        self.tabs.sync_mount(ctx);
        self.products = self.ctx.shop.product_rows().await?;
        let market = self.active_market();
        self.rule = self.ctx.shop.market_rules().rule(&market);
        self.form
            .load(ctx, &Self::schema(), self.rule.to_form_value())
            .await?;
        self.preview.set_source(self.preview_source(&market));
        self.preview.mount(ctx).await
    }

    async fn event(
        &mut self,
        event: ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        if let Some(market) = self.tabs.handle_event(&event, ctx) {
            self.rule = self.ctx.shop.market_rules().rule(&market);
            self.form
                .reload(ctx, &Self::schema(), self.rule.to_form_value())
                .await?;
            let source = self.preview_source(&market);
            self.preview.reload_with_source(source, ctx).await?;
            return Ok(());
        }
        if self.form.handle_event(&event, ctx).is_some() {
            return Ok(());
        }
        if self.form.is_submit_event(&event) {
            let market = self.active_market();
            let store = self.ctx.shop.market_rules().clone();
            let outcome = self
                .form
                .submit_with(&Self::schema(), ctx, |data| async move {
                    store.save(&market, &data).map(|rule| rule.to_form_value())
                })
                .await;
            if outcome == kxed::plugins::livecell::fly::FlyFormOutcome::Saved {
                let market = self.active_market();
                self.rule = self.ctx.shop.market_rules().rule(&market);
                let source = self.preview_source(&market);
                self.preview.reload_with_source(source, ctx).await?;
            }
            return Ok(());
        }
        if self.form.is_reload_event(&event) {
            let market = self.active_market();
            let fresh = self.ctx.shop.market_rules().rule(&market);
            if self.form.finish_reload(ctx, Ok(fresh.to_form_value())) {
                self.rule = fresh;
                let source = self.preview_source(&market);
                self.preview.reload_with_source(source, ctx).await?;
            }
            return Ok(());
        }
        let _ = self.preview.handle_event(&event, ctx).await;
        Ok(())
    }

    fn schema_state(&self, state: &mut PageState) {
        state.form(&self.form).table(&self.preview);
    }

    fn render(&self, body: &mut PageBody<'_>) {
        body.tabs(&self.tabs)
            .infolist(self.summary_infolist())
            .form(
                &self.form,
                Self::schema(),
                FlyFormRender::new().submit_label("保存规则"),
            )
            .table(&self.preview);
    }

    fn clear_state(&mut self) {
        self.form.clear();
        self.preview.clear();
        self.products.clear();
    }
}
