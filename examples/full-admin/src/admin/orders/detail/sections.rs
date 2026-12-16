use super::{OrderDetail, CANCEL, SHIP};
use crate::admin::page::text;
use crate::shop::orders::CARRIERS;
use crate::shop::CURRENCY;
use kxed::plugins::livecell::sdui::{
    Action, Button, Color, Drawer, EmptyState, FlowStep, FlowSteps, Infolist, Menu, MenuItem,
    NumberEntry, Popconfirm, Schema, SchemaNode, Select, SelectOption, StepStatus, Surface,
    TextEntry, TextInput, Textarea, Timeline, TimelineItem,
};

/// 正常流转的四步：订单状态、步骤名与记录里对应的时间字段。
const FLOW: [(&str, &str, &str); 4] = [
    ("pending", "待付款", "placed_at"),
    ("paid", "已付款", "paid_at"),
    ("shipped", "已发货", "shipped_at"),
    ("completed", "已完成", "completed_at"),
];

impl OrderDetail {
    pub(super) fn summary(&self) -> Infolist {
        Infolist::make(self.order.clone())
            .columns(1u8)
            .columns_sm(2u8)
            .columns_md(3u8)
            .surface(Surface::Plain)
            .entry(TextEntry::make("number").label("订单号").copyable())
            .entry(TextEntry::make("customer").label("客户"))
            .entry(
                TextEntry::make("placed_at")
                    .label("下单时间")
                    .viewer_time_zone(),
            )
            .entry(
                NumberEntry::make("goods_amount")
                    .label("商品金额")
                    .currency(CURRENCY),
            )
            .entry(
                NumberEntry::make("shipping_fee")
                    .label("运费")
                    .currency(CURRENCY),
            )
            .entry(
                NumberEntry::make("total")
                    .label("实付金额")
                    .currency(CURRENCY),
            )
            .entry(TextEntry::make("receiver").label("收件人"))
            .entry(TextEntry::make("phone").label("联系电话"))
            .entry(TextEntry::make("address").label("收货地址"))
            .entry(
                TextEntry::make("carrier")
                    .label("快递公司")
                    .placeholder("未发货"),
            )
            .entry(
                TextEntry::make("tracking_no")
                    .label("运单号")
                    .placeholder("未发货")
                    .copyable(),
            )
            .entry(TextEntry::make("note").label("买家备注").placeholder("无"))
    }

    /// 流转步骤条：正常订单按四步推进，当前步骤高亮、已完成步骤带时间；已取消订单仅保留「提交订单」与错误色「订单已取消」。
    pub(super) fn flow(&self) -> FlowSteps {
        let at = |key: &str| text(&self.order, key);
        let status = self.status();
        if status == "cancelled" {
            return FlowSteps::make()
                .label("订单进度")
                .step(
                    FlowStep::make("提交订单")
                        .status(StepStatus::Finish)
                        .at(at("placed_at")),
                )
                .step(
                    FlowStep::make("订单已取消")
                        .status(StepStatus::Error)
                        .at(at("cancelled_at")),
                );
        }
        let current = FLOW.iter().position(|(key, ..)| *key == status);
        let steps = FLOW.iter().enumerate().map(|(index, (_, label, time))| {
            let state = match current {
                Some(current) if index < current => StepStatus::Finish,
                Some(current) if index == current && index + 1 == FLOW.len() => StepStatus::Finish,
                Some(current) if index == current => StepStatus::Process,
                _ => StepStatus::Wait,
            };
            let step = FlowStep::make(*label).status(state);
            match state {
                StepStatus::Wait => step,
                _ => step.at(at(time)),
            }
        });
        FlowSteps::make().label("订单进度").steps(steps)
    }

    pub(super) fn timeline(&self, key: &str, empty: &str) -> SchemaNode {
        let events = self.order[key].as_array().cloned().unwrap_or_default();
        if events.is_empty() {
            return SchemaNode::component(EmptyState::make().description(empty));
        }
        let items = events.iter().enumerate().map(|(index, event)| {
            let detail = format!("{} · {}", text(event, "detail"), text(event, "actor"));
            TimelineItem::make(detail)
                .title(text(event, "title"))
                .datetime(text(event, "at"))
                .viewer_time_zone()
                .color(if index == 0 {
                    Color::Primary
                } else {
                    Color::Gray
                })
        });
        SchemaNode::component(Timeline::make().items(items))
    }

    pub(super) fn actions(&self) -> Schema {
        let status = self.status();
        let mut actions = Schema::new();
        if status == "paid" {
            let carriers = CARRIERS
                .iter()
                .map(|carrier| SelectOption::new(*carrier, *carrier));
            let drawer = Drawer::make(SHIP)
                .heading("发货")
                .description("填写快递公司与运单号，发货后订单进入已发货。")
                .trigger("发货")
                .schema(
                    Schema::new()
                        .component(
                            Select::make("carrier")
                                .label("快递公司")
                                .options(carriers)
                                .required(),
                        )
                        .component(TextInput::make("tracking_no").label("运单号").required()),
                )
                .footer(
                    Schema::new()
                        .component(Button::make("确认发货").variant_default().action(SHIP)),
                );
            actions = actions.component(drawer);
        }
        if status == "shipped" {
            let confirm = Popconfirm::make("complete")
                .variant_default()
                .label("确认收货")
                .title("确认客户已收货？")
                .description("订单将标记为已完成。")
                .confirm_color(Color::Primary);
            actions = actions.component(confirm);
        }
        if matches!(status, "pending" | "paid") {
            let cancel = Drawer::make(CANCEL)
                .heading("取消订单")
                .description("已付款的订单取消后，扣减的库存会退回。")
                .schema(
                    Schema::new().component(
                        Textarea::make("reason")
                            .label("取消原因")
                            .rows(3u16)
                            .required(),
                    ),
                )
                .footer(
                    Schema::new()
                        .component(Button::make("确认取消").action(CANCEL).color(Color::Danger)),
                );
            let menu = Menu::make("更多操作")
                .variant_default()
                .item(MenuItem::action(Action::make("open_cancel").label("取消订单")).danger());
            actions = actions.component(menu).component(cancel);
        }
        actions
    }
}
