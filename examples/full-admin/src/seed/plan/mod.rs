//! 按固定种子生成 90 天的演示数据：同一个 `now` 得到同一份数据。订单金额等于明细之和，规格库存等于流水的最后结存，客户等级按消费总额定级，仪表盘的每个数都能从这几张表算回来。

mod ledger;
mod timeline;

use super::catalog::{ProductSeed, CATEGORIES, GIVEN, PRODUCTS, REGIONS, SURNAMES};
use crate::shop::cents;
use crate::shop::clock::{days, hours, shift};
use crate::shop::entity::{
    category, customer, order, order_event, order_line, product, sku, stock_move,
};
use kxed::plugins::seaorm::audit::DateTimeUtc;
use ledger::{levels, stock};
use timeline::orders;

pub const CUSTOMERS: usize = 80;
pub const ORDERS: usize = 200;
pub const DAYS: i64 = 90;
const LOW_STOCK: i64 = 20;

#[derive(Default)]
pub struct Plan {
    pub categories: Vec<category::Model>,
    pub products: Vec<product::Model>,
    pub skus: Vec<sku::Model>,
    pub customers: Vec<customer::Model>,
    pub orders: Vec<order::Model>,
    pub lines: Vec<order_line::Model>,
    pub events: Vec<order_event::Model>,
    pub moves: Vec<stock_move::Model>,
}

/// 线性同余发生器：示例要每次生成同一份数据，不需要密码学随机。
struct Dice(u64);

impl Dice {
    fn next(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % bound.max(1)
    }
}

pub fn plan(now: DateTimeUtc) -> Plan {
    let mut dice = Dice(20_261_122);
    let mut plan = Plan::default();
    catalog(&mut plan, now);
    people(&mut plan, now);
    orders(&mut plan, &mut dice, now);
    stock(&mut plan, now);
    levels(&mut plan, now);
    plan
}

fn catalog(plan: &mut Plan, now: DateTimeUtc) {
    for (index, (name, parent)) in CATEGORIES.iter().enumerate() {
        let parent_id = CATEGORIES
            .iter()
            .position(|(other, _)| other == parent)
            .map(|at| at as i64 + 1);
        plan.categories.push(category::Model {
            id: index as i64 + 1,
            name: (*name).to_owned(),
            parent_id,
            sort: index as i32,
        });
    }
    let category_id = |name: &str| {
        CATEGORIES
            .iter()
            .position(|(other, _)| *other == name)
            .map_or(1, |at| at as i64 + 1)
    };
    for (index, seed) in PRODUCTS.iter().enumerate() {
        let id = index as i64 + 1;
        let created = shift(now - days(DAYS + 5), hours(index as i64));
        plan.products.push(product::Model {
            id,
            code: format!("P{:04}", 1000 + id),
            name: seed.name.to_owned(),
            category_id: category_id(seed.category),
            status: status(index).to_owned(),
            description: description(seed),
            image: crate::media::for_category(seed.category),
            attributes: format!(
                r#"{{"材质":"{}","产地":"中国深圳","保修":"一年"}}"#,
                seed.material
            ),
            tags: seed.tags.to_owned(),
            low_stock: LOW_STOCK,
            created_at: created,
            updated_at: created,
        });
        for (offset, spec) in seed.specs.iter().enumerate() {
            let sku = plan.skus.len() as i64 + 1;
            plan.skus.push(sku::Model {
                id: sku,
                product_id: id,
                code: format!("P{:04}-{:02}", 1000 + id, offset + 1),
                spec: (*spec).to_owned(),
                price: cents(seed.price) + offset as i64 * 1000,
                stock: 0,
            });
        }
    }
}

/// 最后两件下架、再前两件是草稿，其余在售；草稿与下架商品不进新订单。
fn status(index: usize) -> &'static str {
    match index {
        36 | 37 => "draft",
        38 | 39 => "off_shelf",
        _ => "on_sale",
    }
}

fn description(seed: &ProductSeed) -> String {
    format!(
        "## {}\n\n- 材质：{}\n- 发货：付款后 48 小时内\n- 售后：7 天无理由退换\n",
        seed.name, seed.material
    )
}

fn people(plan: &mut Plan, now: DateTimeUtc) {
    for index in 0..CUSTOMERS {
        let name = format!(
            "{}{}",
            SURNAMES[index % 16],
            GIVEN[(index / 16) * 4 + index % 4]
        );
        let created = shift(now - days(120), hours(index as i64 * 36));
        plan.customers.push(customer::Model {
            id: index as i64 + 1,
            name,
            phone: format!(
                "1{}{:08}",
                [38, 59, 86][index % 3],
                (10_000_000 + index * 7_654_321) % 100_000_000
            ),
            level: "normal".to_owned(),
            tags: String::new(),
            region: REGIONS[index % REGIONS.len()].to_owned(),
            note: String::new(),
            created_at: created.min(now),
        });
    }
}
