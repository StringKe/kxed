//! 盘点清单：按类目树挑商品并逐个规格勾选已盘点（勾选仅保存在本页），覆盖类目树、可勾选列、颜色列、评级列、库存区间筛选、加载遮罩、按钮组与吸顶操作条。

use crate::admin::page::{field, memory_list, PageCtx};
use crate::seed::catalog::CATEGORIES;
use crate::shop::entity::{product, sku};
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::livecell::sdui::{
    record_loader, Action, ActionGroup, Affix, CheckboxColumn, ClosureCtx, ColorColumn,
    CustomFilter, Grid, LoadingOverlay, NumberColumn, NumberInput, RatingColumn, ResourcePage,
    Schema, SchemaRender, Section, SharedRecordSource, Surface, Table, TableEvent, TableQuery,
    TableState, TextColumn, Tree, TreeEvent, TreeNode, TreeState,
};
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, Lazy, LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx,
    RenderSink,
};
use kxed::plugins::seaorm::sea_orm::EntityTrait;
use kxed::serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

pub const PATH: &str = "/components/stocktake";
const TABLE: &str = "stocktake";

/// 规格名里的颜色词到色值，盘点时对照实物颜色。黑白两端各让出一档，色点在白底与深色底上都看得见。
const COLORS: [(&str, &str); 6] = [
    ("曜石黑", "#343a40"),
    ("云雾白", "#dee2e6"),
    ("远峰蓝", "#4c6ef5"),
    ("黑色", "#3b4047"),
    ("白色", "#e9ecef"),
    ("银色", "#adb5bd"),
];

type Counted = Arc<Mutex<BTreeSet<String>>>;

pub struct Stocktake {
    ctx: PageCtx,
    tree: TreeState,
    table: TableState,
    counted: Counted,
}

fn categories() -> Vec<TreeNode> {
    let top = CATEGORIES
        .iter()
        .enumerate()
        .filter(|(_, (_, parent))| parent.is_empty());
    top.map(|(index, (name, _))| {
        let children = CATEGORIES
            .iter()
            .enumerate()
            .filter(|(_, (_, parent))| parent == name);
        TreeNode::new((index + 1).to_string(), *name).children(
            children
                .map(|(child, (label, _))| TreeNode::new((child + 1).to_string(), *label).leaf()),
        )
    })
    .collect()
}

/// 周转评级：近 90 天销量与当前库存之比，按 1 到 5 星分档。
fn turnover(sold: i64, stock: i64) -> u32 {
    let ratio = sold as f64 / stock.max(1) as f64;
    [0.2, 0.5, 1.0, 2.0]
        .iter()
        .filter(|bound| ratio >= **bound)
        .count() as u32
        + 1
}

async fn rows(
    shop: &crate::shop::Shop,
    counted: &Counted,
    category: Option<i64>,
) -> Result<Vec<Value>, ResourceError> {
    let products = product::Entity::find().all(shop.db()).await?;
    let skus = sku::Entity::find().all(shop.db()).await?;
    let moves = shop.move_rows().await?;
    let counted = counted.lock().map(|set| set.clone()).unwrap_or_default();
    Ok(skus
        .iter()
        .filter_map(|sku| {
            let owner = products.iter().find(|item| item.id == sku.product_id)?;
            if category.is_some_and(|id| owner.category_id != id) {
                return None;
            }
            let sold: i64 = moves.iter().filter(|row| row["sku_id"] == json!(sku.id) && row["kind"] == "out").filter_map(|row| row["quantity"].as_i64()).map(i64::abs).sum();
            let color = COLORS.iter().find(|(word, _)| sku.spec.contains(word)).map_or("#adb5bd", |(_, hex)| hex);
            Some(json!({
                "id": sku.id, "code": sku.code, "product": owner.name, "spec": sku.spec, "stock": sku.stock,
                "color": color, "turnover": turnover(sold, sku.stock), "counted": counted.contains(&sku.id.to_string()),
            }))
        })
        .collect())
}

impl Stocktake {
    pub fn new(ctx: PageCtx) -> Self {
        let counted: Counted = Arc::default();
        let table = TableState::new(TABLE, Self::source(&ctx, &counted, None));
        Self {
            tree: TreeState::new("categories", categories()).default_expand_all(),
            table,
            counted,
            ctx,
        }
    }

    fn source(ctx: &PageCtx, counted: &Counted, category: Option<i64>) -> SharedRecordSource {
        let (shop, counted) = (ctx.shop.clone(), counted.clone());
        record_loader(move |query: TableQuery| {
            let (shop, counted) = (shop.clone(), counted.clone());
            async move {
                let bound = |key: &str| {
                    query
                        .filter(key)
                        .and_then(|value| {
                            value
                                .as_str()
                                .map(str::to_owned)
                                .or_else(|| value.as_i64().map(|n| n.to_string()))
                        })
                        .and_then(|text| text.parse::<i64>().ok())
                };
                let (low, high) = (bound("stock_min"), bound("stock_max"));
                let rows = rows(&shop, &counted, category).await?;
                let rows = rows.into_iter().filter(|row| {
                    let stock = row["stock"].as_i64().unwrap_or_default();
                    low.is_none_or(|low| stock >= low) && high.is_none_or(|high| stock <= high)
                });
                let mut rest = query.clone();
                rest.clear_filter("stock_min");
                rest.clear_filter("stock_max");
                Ok(memory_list(rows.collect(), &rest, &["product", "code"]).await?)
            }
        })
    }

    fn table(&self) -> Table {
        let range = Schema::new()
            .component(
                NumberInput::make("stock_min")
                    .label("最少")
                    .integer()
                    .min("0"),
            )
            .component(
                NumberInput::make("stock_max")
                    .label("最多")
                    .integer()
                    .min("0"),
            );
        Table::make(&self.table)
            .stacked_on_narrow()
            .searchable()
            .search_placeholder("商品或规格编码")
            .filter(CustomFilter::make(
                "库存区间",
                ["stock_min", "stock_max"],
                range,
            ))
            .column(CheckboxColumn::make("counted").label("已盘点"))
            .column(
                TextColumn::make("product")
                    .label("商品")
                    .description_below(field("spec")),
            )
            .column(ColorColumn::make("color").label("颜色"))
            .column(TextColumn::make("code").label("规格编码"))
            .column(NumberColumn::make("stock").label("账面库存").align_end())
            .column(RatingColumn::make("turnover").label("周转评级").stars(5))
    }

    async fn reload(&mut self) {
        self.table.load().await;
    }
}

impl LiveComponent for Stocktake {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        self.table.read_location(ctx.path(), ctx.query());
        self.reload().await;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        if let Some(edit) = self.table().edit(&ClosureCtx::empty(), &event) {
            if let Ok(mut counted) = self.counted.lock() {
                if edit.value.as_bool().unwrap_or(edit.value == "true") {
                    counted.insert(edit.key)
                } else {
                    counted.remove(&edit.key)
                };
            }
            self.reload().await;
            return Ok(());
        }
        match event.target.as_str() {
            "clear_counted" => {
                if let Ok(mut counted) = self.counted.lock() {
                    counted.clear();
                }
                ctx.notify("success", "已清空盘点勾选");
                self.reload().await;
                return Ok(());
            }
            "count_all" => {
                let page: Vec<String> = self
                    .table
                    .records()
                    .iter()
                    .map(|record| record.key().to_owned())
                    .collect();
                if let Ok(mut counted) = self.counted.lock() {
                    counted.extend(page);
                }
                ctx.notify("success", "本页规格已全部标记为已盘点");
                self.reload().await;
                return Ok(());
            }
            _ => {}
        }
        if let TreeEvent::Changed = self.tree.handle(&event, ctx).await {
            let category = self
                .tree
                .selected()
                .first()
                .and_then(|id| id.parse::<i64>().ok());
            self.table
                .set_source(Self::source(&self.ctx, &self.counted, category));
            self.reload().await;
            return Ok(());
        }
        match self.table.handle(&event, ctx).await {
            TableEvent::Reload => {
                self.table.sync_url(ctx);
                Ok(())
            }
            TableEvent::Unchanged => Ok(()),
            TableEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
        }
    }

    fn title(&self) -> Option<String> {
        Some("盘点清单".to_owned())
    }

    fn heading(&self) -> Option<String> {
        self.title()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let counted = self
            .table
            .records()
            .iter()
            .filter(|record| record.value()["counted"] == true)
            .count();
        let actions = ActionGroup::make([
            Action::make("count_all").label("本页全部已盘点"),
            Action::make("clear_counted").label("清空勾选"),
        ])
        .inline();
        let bar = Affix::make(Schema::new().component(actions));
        let tree = Section::make("类目")
            .surface(Surface::Auto)
            .schema(Schema::new().component(Tree::make(&self.tree).label("商品类目").with_lines()));
        let table = LoadingOverlay::make()
            .while_loading([TABLE])
            .label("正在刷新盘点清单")
            .content(Schema::new().component(self.table()));
        let list = Section::make("规格清单")
            .description(format!(
                "本页已盘点 {counted} / {}",
                self.table.records().len()
            ))
            .surface(Surface::Auto)
            .column_span(1u16)
            .column_span_md(3u16)
            .schema(Schema::new().component(bar).component(table));
        let body = Grid::make(1u8)
            .columns_md(4u8)
            .schema(Schema::new().component(tree).component(list));
        ResourcePage::make("盘点清单")
            .subheading("按类目挑出规格逐个勾选，勾选只保存在本页")
            .render(
                &ctx,
                Lazy::new(|sink: &mut RenderSink<'_>| ctx.render_ref(&body, sink)),
                sink,
            );
    }
}
