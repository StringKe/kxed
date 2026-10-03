use crate::error::QuoteError;
use kxed::prelude::*;

pub(crate) const MAX_QUANTITY: u32 = 1_000;

const CATALOG: [(&str, u64); 3] = [("apple", 120), ("pear", 95), ("melon", 640)];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct Quote {
    pub sku: String,
    pub quantity: u32,
    pub total_cents: u64,
    pub executed_by: u32,
}

/// 只读计算，重复执行没有副作用，调用方遇到超时也可以重发。
#[dispatch]
pub(crate) async fn quote(sku: String, quantity: u32) -> Result<Quote, QuoteError> {
    if quantity == 0 || quantity > MAX_QUANTITY {
        return Err(QuoteError::InvalidQuantity { max: MAX_QUANTITY });
    }
    let Some(unit_cents) = CATALOG
        .iter()
        .find(|(name, _)| *name == sku)
        .map(|(_, cents)| *cents)
    else {
        return Err(QuoteError::UnknownSku(sku));
    };
    Ok(Quote {
        sku,
        quantity,
        total_cents: unit_cents * u64::from(quantity),
        executed_by: std::process::id(),
    })
}
