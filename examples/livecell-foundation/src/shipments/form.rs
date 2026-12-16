//! 发货单表单：裸字段、普通 Section 与默认收起的可折叠 Section 各一份，验收三种容器的间距与折叠行为。

use super::seed::{CARRIERS, STATUSES};
use kxed::plugins::livecell::sdui::{
    DatePicker, NumberInput, Rule, Schema, Section, Select, SelectOption, TextInput, Textarea,
    Toggle,
};

pub(super) fn schema() -> Schema {
    let delivery = Schema::new()
        .component(
            Textarea::make("destination")
                .label("Destination")
                .rows(3u16)
                .rule(Rule::required()),
        )
        .component(
            Select::make("carrier")
                .label("Carrier")
                .options(CARRIERS.iter().map(|name| SelectOption::new(*name, *name)))
                .required(),
        )
        .component(DatePicker::make("shipped_on").label("Shipped on"));
    let customs = Schema::new()
        .component(NumberInput::make("weight_kg").label("Weight (kg)").min("0"))
        .component(
            NumberInput::make("declared_value")
                .label("Declared value (cents)")
                .min("0"),
        )
        .component(Toggle::make("insured").label("Insured"))
        .component(Textarea::make("notes").label("Handling notes").rows(3u16));
    Schema::new()
        .component(
            TextInput::make("reference")
                .label("Reference")
                .rule(Rule::required())
                .trim(),
        )
        .component(
            TextInput::make("customer")
                .label("Customer")
                .rule(Rule::required())
                .trim(),
        )
        .component(
            Select::make("status")
                .label("Status")
                .options(STATUSES.iter().map(|(v, l)| SelectOption::new(*v, *l)))
                .required(),
        )
        .component(Section::make("Delivery").schema(delivery))
        .component(
            Section::make("Customs and insurance")
                .collapsible()
                .collapsed()
                .schema(customs),
        )
}
