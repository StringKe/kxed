//! 演示数据的订单、明细与时间线：按目标状态逐步推进，晚于 `now` 的节点不生成。

use super::{Dice, Plan, CUSTOMERS, DAYS, ORDERS};
use crate::seed::catalog::STREETS;
use crate::shop::clock::{compact, days, hours, minutes, shift};
use crate::shop::entity::{order, order_event, order_line, sku};
use crate::shop::orders::CARRIERS;
use kxed::plugins::seaorm::audit::DateTimeUtc;

pub(super) fn orders(plan: &mut Plan, dice: &mut Dice, now: DateTimeUtc) {
    let sellable: Vec<i64> = plan
        .products
        .iter()
        .filter(|p| p.status == "on_sale")
        .map(|p| p.id)
        .collect();
    for index in 0..ORDERS {
        let id = index as i64 + 1;
        let age = DAYS - 1 - (index as i64 * DAYS / ORDERS as i64);
        let placed = now - days(age) - hours(dice.next(10) as i64 + 1);
        let customer = &plan.customers[dice.next(CUSTOMERS as u64) as usize];
        let mut goods = 0;
        let mut picked: Vec<i64> = Vec::new();
        for _ in 0..=dice.next(3) {
            let product = sellable[dice.next(sellable.len() as u64) as usize];
            let skus: Vec<&sku::Model> = plan
                .skus
                .iter()
                .filter(|s| s.product_id == product)
                .collect();
            let sku = skus[dice.next(skus.len() as u64) as usize];
            if picked.contains(&sku.id) {
                continue;
            }
            picked.push(sku.id);
            let quantity = 1 + (dice.next(5) / 4) as i64;
            goods += sku.price * quantity;
            plan.lines.push(order_line::Model {
                id: plan.lines.len() as i64 + 1,
                order_id: id,
                product_id: product,
                sku_id: sku.id,
                product_name: plan.products[product as usize - 1].name.clone(),
                spec: sku.spec.clone(),
                unit_price: sku.price,
                quantity,
            });
        }
        let roll = dice.next(100);
        let target = match age {
            0..=2 if roll < 30 => "pending",
            0..=2 if roll < 70 => "paid",
            0..=2 => "shipped",
            3..=9 if roll < 8 => "cancelled",
            3..=9 if roll < 55 => "shipped",
            _ if roll < 8 => "cancelled",
            _ => "completed",
        };
        let street = STREETS[dice.next(STREETS.len() as u64) as usize];
        let mut order = order::Model {
            id,
            number: format!("SO{}{:04}", compact(&placed), id),
            customer_id: customer.id,
            status: "pending".to_owned(),
            goods_amount: goods,
            shipping_fee: if goods >= 9900 { 0 } else { 800 },
            receiver: customer.name.clone(),
            phone: customer.phone.clone(),
            address: format!(
                "{} {}{}号",
                customer.region.replace('/', " "),
                street,
                10 + dice.next(300)
            ),
            carrier: None,
            tracking_no: None,
            note: if roll.is_multiple_of(7) {
                "请工作日送货".to_owned()
            } else {
                String::new()
            },
            placed_at: placed,
            paid_at: None,
            shipped_at: None,
            completed_at: None,
            cancelled_at: None,
        };
        let carrier = CARRIERS[dice.next(CARRIERS.len() as u64) as usize];
        advance(
            plan,
            &mut order,
            target,
            carrier,
            &customer.name.clone(),
            now,
        );
        plan.orders.push(order);
    }
}

fn event(
    plan: &mut Plan,
    order: i64,
    kind: &str,
    title: &str,
    detail: String,
    actor: &str,
    at: DateTimeUtc,
) {
    let id = plan.events.len() as i64 + 1;
    plan.events.push(order_event::Model {
        id,
        order_id: order,
        kind: kind.to_owned(),
        title: title.to_owned(),
        detail,
        actor: actor.to_owned(),
        at,
    });
}

/// 按目标状态推进时间线，推进到的时刻晚于 `now` 时停在上一个状态。
fn advance(
    plan: &mut Plan,
    order: &mut order::Model,
    target: &str,
    carrier: &str,
    buyer: &str,
    now: DateTimeUtc,
) {
    let id = order.id;
    event(
        plan,
        id,
        "operation",
        "提交订单",
        format!(
            "应付 ¥{:.2}",
            (order.goods_amount + order.shipping_fee) as f64 / 100.0
        ),
        buyer,
        order.placed_at,
    );
    if target == "pending" {
        return;
    }
    if target == "cancelled" {
        let at = shift(order.placed_at, minutes(30));
        order.status = "cancelled".to_owned();
        order.cancelled_at = Some(at);
        event(
            plan,
            id,
            "operation",
            "取消订单",
            "超时未付款，系统自动取消".to_owned(),
            "系统",
            at,
        );
        return;
    }
    let paid = shift(order.placed_at, minutes(4));
    order.status = "paid".to_owned();
    order.paid_at = Some(paid);
    event(
        plan,
        id,
        "operation",
        "付款",
        "微信支付".to_owned(),
        buyer,
        paid,
    );
    let shipped = shift(paid, hours(18));
    if target == "paid" || shipped > now {
        return;
    }
    let tracking = format!(
        "{}{:010}",
        carrier_code(carrier),
        3_100_000_000_u64 + id as u64 * 7_919
    );
    order.status = "shipped".to_owned();
    order.carrier = Some(carrier.to_owned());
    order.tracking_no = Some(tracking.clone());
    order.shipped_at = Some(shipped);
    event(
        plan,
        id,
        "operation",
        "发货",
        format!("{carrier} {tracking}"),
        "仓库 小周",
        shipped,
    );
    event(
        plan,
        id,
        "logistics",
        "仓库已发货",
        format!("{carrier} 已揽收，运单号 {tracking}"),
        carrier,
        shipped,
    );
    for (offset, title, detail) in [
        (10, "运输中", "快件已到达转运中心"),
        (40, "派送中", "快递员正在派送"),
    ] {
        let at = shift(shipped, hours(offset));
        if at <= now {
            event(plan, id, "logistics", title, detail.to_owned(), carrier, at);
        }
    }
    let completed = shift(shipped, days(3));
    if target == "shipped" || completed > now {
        return;
    }
    order.status = "completed".to_owned();
    order.completed_at = Some(completed);
    event(
        plan,
        id,
        "logistics",
        "已签收",
        "收件人已签收".to_owned(),
        carrier,
        completed - hours(20),
    );
    event(
        plan,
        id,
        "operation",
        "确认收货",
        "签收 7 天后自动确认".to_owned(),
        "系统",
        completed,
    );
}

fn carrier_code(carrier: &str) -> String {
    match carrier {
        "顺丰速运" => "SF",
        "中通快递" => "ZT",
        "圆通速递" => "YT",
        _ => "JD",
    }
    .to_owned()
}
