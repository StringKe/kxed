//! 演示数据的库存流水与客户定级：流水最后结存回写规格库存，等级与标签按订单算回客户。

use super::{Plan, DAYS};
use crate::shop::clock::{compact, days};
use crate::shop::entity::{order, stock_move};
use kxed::plugins::seaorm::audit::DateTimeUtc;

/// 期初入库量按「已售 + 目标结存」倒推；每 9 个规格里有 1 个的目标结存低于预警线，工作台因此有库存预警。
pub(super) fn stock(plan: &mut Plan, now: DateTimeUtc) {
    let opening = now - days(DAYS + 5);
    let restock = now - days(DAYS / 2);
    let sold: Vec<(i64, i64, DateTimeUtc, String)> = plan
        .lines
        .iter()
        .filter_map(|line| {
            let order = &plan.orders[line.order_id as usize - 1];
            order
                .paid_at
                .filter(|_| order.status != "cancelled")
                .map(|at| (line.sku_id, line.quantity, at, order.number.clone()))
        })
        .collect();
    let mut moves: Vec<(i64, DateTimeUtc, i64, &str, String, &str)> = Vec::new();
    for sku in &plan.skus {
        let own: Vec<&(i64, i64, DateTimeUtc, String)> =
            sold.iter().filter(|s| s.0 == sku.id).collect();
        let total: i64 = own.iter().map(|s| s.1).sum();
        let before: i64 = own.iter().filter(|s| s.2 < restock).map(|s| s.1).sum();
        let remaining = if sku.id % 9 == 4 {
            3 + sku.id % 12
        } else {
            40 + (sku.id * 37) % 160
        };
        let mut refill = if sku.id % 3 == 0 { 50 } else { 0 };
        if total + remaining - refill < before {
            refill = 0;
        }
        moves.push((
            sku.id,
            opening,
            total + remaining - refill,
            "期初入库",
            "PO20260801".to_owned(),
            "仓库 小周",
        ));
        if refill > 0 {
            moves.push((
                sku.id,
                restock,
                refill,
                "采购入库",
                format!("PO{}", compact(&restock)),
                "仓库 小周",
            ));
        }
        for (_, quantity, at, number) in own {
            moves.push((sku.id, *at, -quantity, "订单出库", number.clone(), "系统"));
        }
    }
    moves.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
    for (sku, at, delta, reason, reference, actor) in moves {
        let row = &mut plan.skus[sku as usize - 1];
        row.stock += delta;
        let id = plan.moves.len() as i64 + 1;
        plan.moves.push(stock_move::Model {
            id,
            sku_id: sku,
            kind: if delta > 0 { "in" } else { "out" }.to_owned(),
            quantity: delta.abs(),
            balance: row.stock,
            reason: reason.to_owned(),
            reference,
            actor: actor.to_owned(),
            at,
        });
    }
}

/// 客户建档早于首单；等级与标签按消费总额、订单数和建档时间给出。
pub(super) fn levels(plan: &mut Plan, now: DateTimeUtc) {
    for customer in &mut plan.customers {
        let own: Vec<&order::Model> = plan
            .orders
            .iter()
            .filter(|o| o.customer_id == customer.id)
            .collect();
        if let Some(first) = own.iter().map(|o| o.placed_at).min() {
            customer.created_at = customer.created_at.min(first - days(1));
        }
        let paid: Vec<&&order::Model> = own.iter().filter(|o| o.status != "cancelled").collect();
        let spent: i64 = paid.iter().map(|o| o.goods_amount + o.shipping_fee).sum();
        customer.level = match spent {
            300_000.. => "platinum",
            150_000.. => "gold",
            60_000.. => "silver",
            _ => "normal",
        }
        .to_owned();
        let mut tags = Vec::new();
        if paid.len() >= 4 {
            tags.push("复购");
        }
        if spent >= 300_000 {
            tags.push("大客户");
        }
        if customer.created_at > now - days(30) {
            tags.push("新客");
        }
        if customer.id % 11 == 0 {
            tags.push("企业采购");
        }
        customer.tags = tags.join(",");
        if customer.id % 13 == 0 {
            customer.note = "偏好顺丰，开具公司抬头发票".to_owned();
        }
    }
}
