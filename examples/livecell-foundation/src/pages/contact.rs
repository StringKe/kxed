//! 绑定 `contact.save` 的联系人字段组。规则只写在 `Contact` 上，字段只管展示：即时校验与提交都经同一个 procedure，服务端结论只有一份。
//! 浏览器不从 garde 生成约束属性，`required` 标记在字段上声明。字段本身不写 SQL。

use super::SAVES;
use kxed::plugins::livecell::sdui::{
    Checkbox, Grid, Html, NumberInput, Schema, Select, SelectOption, TextInput, TextTransform,
};
use kxed::prelude::*;
use std::sync::atomic::Ordering;

#[derive(Debug, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Plan {
    #[default]
    Team,
    Enterprise,
}

/// 没碰过的字段不在提交面里，因此全部带缺省；可选字段留空时不判格式。
#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Contact {
    #[serde(default)]
    #[garde(length(min = 1), email)]
    pub email: String,
    #[serde(default)]
    #[garde(custom(optional_url))]
    pub website: String,
    #[serde(default)]
    #[garde(custom(optional_slug))]
    pub slug: String,
    #[serde(default)]
    #[garde(inner(range(min = 1, max = 50)))]
    pub seats: Option<u32>,
    #[serde(default)]
    #[garde(skip)]
    pub plan: Plan,
    #[serde(default)]
    #[garde(custom(required_for_enterprise(&self.plan)))]
    pub department: String,
    #[serde(default)]
    #[garde(custom(accepted))]
    pub terms: bool,
}

fn optional_url(value: &str, _: &()) -> garde::Result {
    if value.is_empty() {
        return Ok(());
    }
    garde::rules::url::apply(&value, ())
}

fn optional_slug(value: &str, _: &()) -> garde::Result {
    let length = value.chars().count();
    let dashed = value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if value.is_empty() || ((3..=24).contains(&length) && dashed) {
        return Ok(());
    }
    Err(garde::Error::new(
        "Workspace slug must be 3 to 24 letters, digits, dashes or underscores",
    ))
}

fn required_for_enterprise(plan: &Plan) -> impl FnOnce(&str, &()) -> garde::Result + '_ {
    move |value, _| match plan {
        Plan::Enterprise if value.trim().is_empty() => Err(garde::Error::new(
            "Department is required for enterprise accounts",
        )),
        _ => Ok(()),
    }
}

fn accepted(value: &bool, _: &()) -> garde::Result {
    if *value {
        return Ok(());
    }
    Err(garde::Error::new("Accept the terms to continue"))
}

/// 校验通过后才计数；返回值是脱水后的提交面，disabled 字段整条路径已消失。
#[mutation(name = "contact.save", public)]
pub(crate) async fn save_contact(_ctx: &AppCtx, input: Contact) -> Result<Contact, AppErr> {
    SAVES.fetch_add(1, Ordering::AcqRel);
    Ok(input)
}

/// 邮箱：tooltip 与跨列都由字段通用层写出，控件本身不认识这两件事。
fn email() -> TextInput {
    TextInput::make("email")
        .label("Email")
        .required()
        .tooltip("Delivery receipts go here, nothing else")
        .helper_text("We never share it")
        .column_span(2u16)
        .column_span_md(1u16)
        .copyable()
        .copy_label("Copy email")
        .live()
}

fn website() -> TextInput {
    TextInput::make("website")
        .label("Website")
        .placeholder("https://example.com")
        .after_label(Html::text("optional"))
        .live()
}

/// 提交面上做 trim 加小写，procedure 收到的已经归一。
fn slug() -> TextInput {
    TextInput::make("slug")
        .label("Slug")
        .trim()
        .transform(TextTransform::Lowercase)
        .below_content(Html::text("Lowercased on submit"))
        .live()
}

fn seats() -> NumberInput {
    NumberInput::make("seats")
        .label("Seats")
        .column_span(1u16)
        .live()
}

fn plan() -> Select {
    Select::make("plan")
        .label("Plan")
        .options([
            SelectOption::new("team", "Team"),
            SelectOption::new("enterprise", "Enterprise"),
        ])
        .value("team")
        .live()
}

fn department() -> TextInput {
    TextInput::make("department").label("Department").live()
}

fn terms() -> Checkbox {
    Checkbox::make("terms")
        .label("I accept the terms")
        .required()
        .live()
}

/// 内部备注：disabled 字段默认不进提交面，也不带 restore 标记。
fn locked_note() -> TextInput {
    TextInput::make("internal_note")
        .label("Internal note")
        .value("set by support")
        .disabled()
        .tooltip("Support-owned, not submitted")
        .live()
}

/// 栅格列数由 `Grid` 写出，跨列由字段自己的 `--kxed-span*` 决定。
pub fn schema() -> Schema {
    Schema::bind(save_contact).component(
        Grid::make(2u8).schema(
            Schema::new()
                .component(email())
                .component(website())
                .component(slug())
                .component(seats())
                .component(plan())
                .component(department())
                .component(terms())
                .component(locked_note()),
        ),
    )
}
