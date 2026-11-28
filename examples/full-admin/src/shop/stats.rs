//! 仪表盘与工作台的读数，全部由订单、明细与客户表聚合：销售额只计已付款及之后状态的订单，统计窗口取最近 N 天（含当日），对比期取紧邻的前 N 天。

use super::entity::{category, customer, order, order_line, product};
use super::{clock, now, Shop};
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::seaorm::sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter};
use std::collections::BTreeMap;

pub const RANGES: [(u32, &str); 3] = [(7, "近 7 天"), (30, "近 30 天"), (90, "近 90 天")];

pub fn range_label(days: u32) -> &'static str {
    RANGES
        .iter()
        .find(|(value, _)| *value == days)
        .map_or("近 30 天", |(_, label)| label)
}

/// 一个统计窗口的读数，金额单位是分。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Period {
    pub sales: i64,
    pub orders: u64,
    pub new_customers: u64,
    pub cancelled: u64,
}

impl Period {
    pub fn average(&self) -> i64 {
        if self.orders == 0 {
            0
        } else {
            self.sales / self.orders as i64
        }
    }
}

#[derive(Clone, Debug)]
pub struct Analysis {
    pub current: Period,
    pub previous: Period,
    /// 每天的销售额：日期标签（MM-DD）与金额（分）。
    pub daily: Vec<(String, i64)>,
    /// 每天的成交订单数，与 `daily` 同序。
    pub daily_orders: Vec<u64>,
    /// 每天的新客户数，与 `daily` 同序。
    pub daily_customers: Vec<u64>,
    /// 订单状态到订单数，含已取消。
    pub statuses: BTreeMap<String, u64>,
    /// 热销商品：名称、销量、销售额。
    pub top: Vec<(String, i64, i64)>,
    /// 分类销售额。
    pub categories: Vec<(String, i64)>,
}

impl Analysis {
    pub fn empty() -> Self {
        Self {
            current: Period::default(),
            previous: Period::default(),
            daily: Vec::new(),
            daily_orders: Vec::new(),
            daily_customers: Vec::new(),
            statuses: BTreeMap::new(),
            top: Vec::new(),
            categories: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Todo {
    pub to_ship: u64,
    pub to_pay: u64,
    pub shipped: u64,
    pub low_stock: u64,
    pub today_orders: u64,
    pub today_sales: i64,
    pub today_cancelled: u64,
    pub today_customers: u64,
}

fn sold(status: &str) -> bool {
    matches!(status, "paid" | "shipped" | "completed")
}

impl Shop {
    pub async fn analysis(&self, days: u32) -> Result<Analysis, ResourceError> {
        let at = now();
        let today = clock::day(&at);
        let start = today - clock::days(i64::from(days) - 1);
        let previous_start = start - clock::days(i64::from(days));
        let orders = order::Entity::find().all(self.db()).await?;
        let lines = order_line::Entity::find().all(self.db()).await?;
        let products: BTreeMap<i64, i64> = product::Entity::find()
            .all(self.db())
            .await?
            .into_iter()
            .map(|p| (p.id, p.category_id))
            .collect();
        let categories: BTreeMap<i64, String> = category::Entity::find()
            .all(self.db())
            .await?
            .into_iter()
            .map(|c| (c.id, c.name))
            .collect();
        let customers = customer::Entity::find().all(self.db()).await?;
        let mut analysis = Analysis::empty();
        let mut daily: BTreeMap<_, i64> = (0..days)
            .map(|offset| (start + clock::days(i64::from(offset)), 0))
            .collect();
        let mut daily_orders: BTreeMap<_, u64> = daily.keys().map(|day| (*day, 0)).collect();
        let mut daily_customers = daily_orders.clone();
        let mut in_window = Vec::new();
        for order in &orders {
            let day = clock::day(&order.placed_at);
            let period = if day >= start {
                in_window.push(order.id);
                *analysis.statuses.entry(order.status.clone()).or_default() += 1;
                &mut analysis.current
            } else if day >= previous_start {
                &mut analysis.previous
            } else {
                continue;
            };
            if sold(&order.status) {
                period.sales += super::orders::payable(order);
                period.orders += 1;
                if let Some(amount) = daily.get_mut(&day) {
                    *amount += super::orders::payable(order);
                    *daily_orders.entry(day).or_default() += 1;
                }
            } else if order.status == "cancelled" {
                period.cancelled += 1;
            }
        }
        for customer in &customers {
            let day = clock::day(&customer.created_at);
            if day >= start {
                analysis.current.new_customers += 1;
                if let Some(count) = daily_customers.get_mut(&day) {
                    *count += 1;
                }
            } else if day >= previous_start {
                analysis.previous.new_customers += 1;
            }
        }
        let sold_orders: Vec<i64> = orders
            .iter()
            .filter(|o| in_window.contains(&o.id) && sold(&o.status))
            .map(|o| o.id)
            .collect();
        let mut top: BTreeMap<String, (i64, i64)> = BTreeMap::new();
        let mut by_category: BTreeMap<String, i64> = BTreeMap::new();
        for line in lines
            .iter()
            .filter(|line| sold_orders.contains(&line.order_id))
        {
            let entry = top.entry(line.product_name.clone()).or_default();
            entry.0 += line.quantity;
            entry.1 += line.quantity * line.unit_price;
            let category = products
                .get(&line.product_id)
                .and_then(|id| categories.get(id))
                .cloned()
                .unwrap_or_default();
            *by_category.entry(category).or_default() += line.quantity * line.unit_price;
        }
        let mut top: Vec<(String, i64, i64)> = top
            .into_iter()
            .map(|(name, (qty, amount))| (name, qty, amount))
            .collect();
        top.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        top.truncate(5);
        analysis.top = top;
        let mut categories: Vec<(String, i64)> = by_category.into_iter().collect();
        categories.sort_by_key(|category| std::cmp::Reverse(category.1));
        analysis.categories = categories;
        analysis.daily_orders = daily_orders.into_values().collect();
        analysis.daily_customers = daily_customers.into_values().collect();
        analysis.daily = daily
            .into_iter()
            .map(|(day, amount)| (clock::month_day(day), amount))
            .collect();
        Ok(analysis)
    }

    pub async fn todo(&self) -> Result<Todo, ResourceError> {
        let count = |status: &'static str| {
            order::Entity::find()
                .filter(order::Column::Status.eq(status))
                .count(self.db())
        };
        let start = clock::start_of(clock::day(&now()));
        let today_orders = order::Entity::find()
            .filter(order::Column::PlacedAt.gte(start))
            .all(self.db())
            .await?;
        Ok(Todo {
            to_ship: count("paid").await?,
            to_pay: count("pending").await?,
            shipped: count("shipped").await?,
            low_stock: self.low_stock().await?.len() as u64,
            today_orders: today_orders.len() as u64,
            today_cancelled: today_orders
                .iter()
                .filter(|o| o.status == "cancelled")
                .count() as u64,
            today_customers: customer::Entity::find()
                .filter(customer::Column::CreatedAt.gte(start))
                .count(self.db())
                .await?,
            today_sales: today_orders
                .iter()
                .filter(|o| sold(&o.status))
                .map(super::orders::payable)
                .sum(),
        })
    }
}
