use super::attrs::default_text;
use syn::{Expr, RangeLimits};

/// `#[arg(range = 1..=256)]`：`expr` 原样进入生成的校验函数，`text` 写进帮助与报错。
pub(super) struct Range {
    pub(super) expr: Expr,
    pub(super) text: String,
}

/// 端点只收数字字面量：帮助里要给出确切的范围，常量名对运维没有意义。
pub(super) fn parse(expr: Expr) -> syn::Result<Range> {
    let unsupported = || {
        syn::Error::new_spanned(
            &expr,
            "#[arg] range takes number literals such as range = 1..=256 or range = 1..",
        )
    };
    let Expr::Range(range) = &expr else {
        return Err(unsupported());
    };
    if range.start.is_none() && range.end.is_none() {
        return Err(unsupported());
    }
    let bound = |bound: &Option<Box<Expr>>| match bound {
        Some(bound) => default_text(bound).map_err(|_| unsupported()),
        None => Ok(String::new()),
    };
    let limits = match range.limits {
        RangeLimits::HalfOpen(_) => "..",
        RangeLimits::Closed(_) => "..=",
    };
    let text = format!("{}{limits}{}", bound(&range.start)?, bound(&range.end)?);
    Ok(Range { expr, text })
}
