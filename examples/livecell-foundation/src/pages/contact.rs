//! 带声明式校验的联系人字段组。渲染与服务端校验读同一组 `Field` 声明，
//! 浏览器约束属性与服务端结论因此不会分叉。字段本身不写 SQL，保存在 handler 里完成。

use kxed::plugins::livecell::sdui::{
    Checkbox, Dehydrator, Grid, Html, NumberInput, Rule, Schema, Select, SelectOption, TextInput,
    TextTransform, Validator,
};
use kxed::serde_json;

/// 邮箱：必填加格式。tooltip 与跨列都由字段通用层写出，控件本身不认识这两件事。
fn email() -> TextInput {
    TextInput::make("email")
        .label("Email")
        .rule(Rule::required())
        .rule(Rule::email())
        .tooltip("Delivery receipts go here, nothing else")
        .helper_text("We never share it")
        .column_span(2u16)
        .column_span_md(1u16)
        .copyable()
        .copy_label("Copy email")
        .live()
}

/// 站点地址：可选字段，留空不报格式错误，只有填了才判定。
fn website() -> TextInput {
    TextInput::make("website")
        .label("Website")
        .rule(Rule::url())
        .placeholder("https://example.com")
        .after_label(Html::text("optional"))
        .live()
}

/// 短标识：三条规则合起来同时写出 minlength、maxlength 与 pattern。
/// 提交面上再做 trim 加小写，作者闭包不必重复归一。
fn slug() -> TextInput {
    TextInput::make("slug")
        .label("Slug")
        .rule(Rule::min_length(3))
        .rule(Rule::max_length(24))
        .rule(Rule::alpha_dash())
        .validation_attribute("Workspace slug")
        .trim()
        .transform(TextTransform::Lowercase)
        .below_content(Html::text("Lowercased on submit"))
        .live()
}

/// 席位数：区间加整数，两条规则一起写出 min、max、step 与 inputmode。
fn seats() -> NumberInput {
    NumberInput::make("seats")
        .label("Seats")
        .rule(Rule::between(1.0, 50.0))
        .rule(Rule::integer())
        .validation_message("between", "席位数必须在 1 与 50 之间")
        .column_span(1u16)
        .live()
}

/// 套餐：`department` 的必填条件读它的取值。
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

/// 部门：只有企业账号才必填，条件由另一字段的取值决定。
fn department() -> TextInput {
    TextInput::make("department")
        .label("Department")
        .rule(Rule::required_if_equals("plan", "enterprise"))
        .live()
}

/// 条款：`accepted` 属于隐含必填家族，空值也要判定，因此不勾就报错。
fn terms() -> Checkbox {
    Checkbox::make("terms")
        .label("I accept the terms")
        .rule(Rule::accepted())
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

/// 渲染用的字段组。栅格列数由 `Grid` 写出，跨列由字段自己的 `--kxed-span*` 决定。
pub fn schema() -> Schema {
    Schema::new().component(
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

/// 保存前的批量校验器。字段声明只有一处，规则不会与渲染出的约束属性漂移。
pub fn validator() -> Validator {
    Validator::new()
        .field(&email())
        .field(&website())
        .field(&slug())
        .field(&seats())
        .field(&department())
        .field(&terms())
}

/// 校验通过后的提交面：disabled 字段整条路径消失，声明式管线已经跑过。
pub fn submitted(store: &serde_json::Value) -> serde_json::Value {
    Dehydrator::new()
        .field(&email())
        .field(&website())
        .field(&slug())
        .field(&seats())
        .field(&plan())
        .field(&department())
        .field(&terms())
        .field(&locked_note())
        .apply(store)
}
