//! 商品表单：分三步的向导，基本信息 -> 规格与库存 -> 图片与上架确认，新建与编辑共用。
//! 已有规格的库存只能经入库出库流水变化，编辑时库存输入框禁用，新增的规格才能填期初库存。

use crate::admin::categories;
use crate::admin::page::{int, list, number, text};
use crate::media;
use crate::shop::catalog::{ProductDraft, STATUSES, SkuDraft};
use crate::shop::{CURRENCY, Shop, cents};
use kxed::plugins::livecell::sdui::{
    ClosureCtx, Hidden, KeyValue, MarkdownEditor, NumberInput, Placeholder, Radio, RadioOption,
    Repeater, Schema, Select, SelectOption, Step, TagsInput, TextInput, Wizard,
};
use kxed::serde_json::{Map, Value};

pub const SUGGESTED_TAGS: [&str; 5] = ["热销", "新品", "限时折扣", "包邮", "爆款"];

fn existing(ctx: &ClosureCtx<'_>) -> bool {
    ctx.get("id").is_some_and(|id| !id.is_null())
}

/// 规格条目的 `id` 是 Repeater 的条目身份，新增条目也会被补上；库里的规格另由 `sku_id` 标明。
fn saved_sku(ctx: &ClosureCtx<'_>) -> bool {
    match ctx.get("sku_id") {
        Some(Value::Number(id)) => id.as_i64().is_some_and(|id| id > 0),
        Some(Value::String(id)) => id.trim().parse::<i64>().is_ok_and(|id| id > 0),
        _ => false,
    }
}

fn basics() -> Schema {
    Schema::new()
        .component(
            TextInput::make("code")
                .label("商品编码")
                .placeholder("例如 P0041")
                .helper_text("全店唯一，保存后不能修改")
                .required()
                .disabled_if(existing),
        )
        .component(
            TextInput::make("name")
                .label("商品名称")
                .required()
                .column_span(2u16),
        )
        .component(
            Select::make("category_id")
                .label("类目")
                .options(categories::leaf_options())
                .searchable()
                .required(),
        )
        .component(
            TagsInput::make("tags")
                .label("标签")
                .suggestions(SUGGESTED_TAGS)
                .max_tags(5),
        )
        .component(
            KeyValue::make("attributes")
                .label("商品参数")
                .key_label("参数")
                .value_label("取值")
                .add_label("添加参数"),
        )
        .component(
            MarkdownEditor::make("description")
                .label("商品详情")
                .rows(6u16)
                .column_span(2u16),
        )
}

fn skus(shop: Option<Shop>) -> Schema {
    let mut code = TextInput::make("code")
        .label("规格编码")
        .placeholder("例如 P1001-RED-XL")
        .live()
        .required()
        .disabled_if(saved_sku);
    if let Some(shop) = shop {
        code = code.after_state_updated_async(move |input| {
            let shop = shop.clone();
            async move { super::sku_lookup::lookup_code(&shop, &input).await }
        });
    }
    let line = Schema::new()
        .component(Hidden::make("sku_id"))
        .component(code)
        .component(super::sku_lookup::hint())
        .component(
            TextInput::make("spec")
                .label("规格")
                .placeholder("颜色 / 型号")
                .required(),
        )
        .component(
            NumberInput::make("price")
                .label("售价")
                .prefix(CURRENCY)
                .min("0.01")
                .step("0.01")
                .required(),
        )
        .component(
            NumberInput::make("stock")
                .label("期初库存")
                .integer()
                .min("0")
                .helper_text("已有规格的库存请走入库出库")
                .disabled_if(saved_sku),
        );
    Schema::new()
        .component(
            Repeater::make("skus")
                .label("规格")
                .schema(line)
                .add_label("添加规格")
                .min_items(1usize)
                .max_items(12usize)
                .item_label(|ctx: &ClosureCtx<'_>| {
                    ctx.get("spec")
                        .and_then(Value::as_str)
                        .filter(|spec| !spec.is_empty())
                        .unwrap_or("新规格")
                        .to_owned()
                }),
        )
        .component(
            NumberInput::make("low_stock")
                .label("库存预警线")
                .integer()
                .min("0")
                .helper_text("任一规格低于这个数量时出现在工作台的库存预警里")
                .required(),
        )
}

fn publish() -> Schema {
    let images = media::library()
        .into_iter()
        .map(|(url, name)| SelectOption::new(url, name));
    let statuses = STATUSES
        .iter()
        .map(|(value, label)| RadioOption::new(*value, *label));
    Schema::new()
        .component(Select::make("image").label("主图").options(images).required())
        .component(Radio::make("status").label("上架状态").options(statuses).required())
        .component(Placeholder::make("confirm").label("上架确认").content(|ctx: &ClosureCtx<'_>| {
            let name = ctx.get("name").and_then(Value::as_str).unwrap_or("这件商品");
            let count = ctx.get("skus").and_then(Value::as_array).map_or(0, Vec::len);
            format!("{name}，共 {count} 个规格。保存后在售商品立即出现在店铺里，草稿与已下架的商品顾客看不到。")
        }))
}

pub fn schema(shop: Option<Shop>) -> Schema {
    Schema::new().component(
        Wizard::make("step").steps([
            Step::make("基本信息")
                .description("名称、类目与详情")
                .schema(basics()),
            Step::make("规格与库存")
                .description("售价、期初库存与预警线")
                .schema(skus(shop)),
            Step::make("图片与上架")
                .description("主图与上架状态")
                .schema(publish()),
        ]),
    )
}

pub fn blank(low_stock: i64) -> Value {
    kxed::serde_json::json!({"status": "draft", "low_stock": low_stock, "skus": [{"spec": "标准版", "stock": 0}], "image": media::url(1)})
}

/// KeyValue 的取值可能是对象，也可能是 `{key, value}` 数组，两种都收。
fn attributes(value: Option<&Value>) -> Map<String, Value> {
    match value {
        Some(Value::Object(map)) => map.clone(),
        Some(Value::Array(rows)) => rows
            .iter()
            .filter_map(|row| {
                Some((
                    row.get("key")?.as_str()?.trim().to_owned(),
                    row.get("value").cloned().unwrap_or(Value::Null),
                ))
            })
            .filter(|(key, _)| !key.is_empty())
            .collect(),
        _ => Map::new(),
    }
}

pub fn draft(data: &Value) -> ProductDraft {
    let skus = data
        .get("skus")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    ProductDraft {
        code: text(data, "code"),
        name: text(data, "name"),
        category_id: int(data, "category_id"),
        status: text(data, "status"),
        description: text(data, "description"),
        image: text(data, "image"),
        attributes: attributes(data.get("attributes")),
        tags: list(data, "tags"),
        low_stock: int(data, "low_stock"),
        skus: skus
            .iter()
            .map(|line| SkuDraft {
                id: Some(int(line, "sku_id")).filter(|id| *id > 0),
                code: text(line, "code"),
                spec: text(line, "spec"),
                price: cents(number(line, "price")),
                stock: int(line, "stock"),
            })
            .collect(),
    }
}
