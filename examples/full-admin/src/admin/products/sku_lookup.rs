//! 规格编码填完后查一次库：编码被别的规格占用时在条目下方说明归属；没被占用且规格名还空着时，按编码后缀带出规格名。
//! 提示写在条目的 `$code_hint` 里，只给渲染读，不进提交面；通过字段自声明 `after_state_updated_async` 直接挂在规格编码字段上。

use crate::shop::Shop;
use crate::shop::entity::{product, sku};
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::livecell::sdui::{ClosureCtx, FieldMutations, FieldUpdateInput, Placeholder};
use kxed::plugins::seaorm::sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use kxed::serde_json::Value;

pub const HINT: &str = "$code_hint";

/// 条目里紧跟规格编码的提示块，没有提示时不渲染。
pub fn hint() -> Placeholder {
    let text = |ctx: &ClosureCtx<'_>| ctx.get(HINT).and_then(Value::as_str).map(str::to_string);
    Placeholder::make("code_hint")
        .visible(move |ctx: &ClosureCtx<'_>| text(ctx).is_some())
        .content(move |ctx: &ClosureCtx<'_>| text(ctx).unwrap_or_default())
}

pub async fn lookup_code(
    shop: &Shop,
    input: &FieldUpdateInput,
) -> Result<FieldMutations, ResourceError> {
    let code = input.as_str().unwrap_or_default().trim().to_uppercase();
    if code.is_empty() {
        return Ok(FieldMutations::new().clear_sibling_hint(HINT));
    }
    let owner = sku::Entity::find()
        .filter(sku::Column::Code.eq(code.as_str()))
        .find_also_related(product::Entity)
        .one(shop.db())
        .await?;
    let mut mutations = FieldMutations::new();
    let hint = match owner {
        Some((sku, product)) => {
            let name = product.map_or_else(|| "已删除的商品".to_string(), |p| p.name);
            format!("编码 {code} 已被「{name} · {}」使用，请换一个", sku.spec)
        }
        None => {
            let derived = derived_spec(&code);
            if let Some(derived) = &derived {
                mutations = mutations.set_sibling_if_empty("spec", derived.as_str());
            }
            match derived {
                Some(derived) => format!("编码 {code} 可用，规格按后缀带出「{derived}」"),
                None => format!("编码 {code} 可用"),
            }
        }
    };
    Ok(mutations.set_sibling_hint(HINT, hint))
}

/// `P1001-RED-XL` 的后缀 `RED-XL` 带出「RED / XL」；纯数字序号（如 `-01`）不是规格名。
fn derived_spec(code: &str) -> Option<String> {
    let (_, suffix) = code.split_once('-')?;
    let parts: Vec<&str> = suffix
        .split('-')
        .filter(|part| !part.is_empty() && !part.chars().all(|c| c.is_ascii_digit()))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" / "))
}
