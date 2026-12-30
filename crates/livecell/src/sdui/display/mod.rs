//! 独立展示组件：Badge、Burger、Tag、Indicator、Divider、Code、QrCode 与 NumberFormatter。都是无状态的纯展示 `SchemaComponent`，不取数、不轮询，服务端预先算好文本与颜色。

mod badge;
mod burger;
mod code;
mod divider;
mod empty;
mod indicator;
mod money;
mod money_value;
mod multi_money;
mod number;
mod phone_preview;
mod qr;
mod qr_code;
mod state;
mod tag;
#[cfg(test)]
mod tests;
mod text;

pub use badge::{Badge, BadgeVariant};
pub use burger::Burger;
pub use code::Code;
pub use divider::{Divider, DividerLabelPosition, DividerOrientation};
#[cfg(any(feature = "fly", test))]
pub(crate) use empty::EMPTY_TEXT;
pub use empty::EmptyValue;
pub(crate) use empty::{empty_text, render_empty};
pub use indicator::{Indicator, IndicatorPosition};
pub(crate) use money::MoneyDisplay;
pub use money_value::MoneyValue;
pub(crate) use multi_money::MultiMoneyDisplay;
pub(crate) use number::{
    CURRENCY_PRECISION, NumberFormat, currency_text, number_format_builders, viewer_locale_text,
};
pub use number::{NumberFormatter, format_number};
pub use phone_preview::PhonePreview;
pub use qr::render_qr_svg;
pub use qr_code::QrCode;
pub(crate) use state::{StateDisplay, state_builders};
pub use tag::Tag;
pub use text::{TextBlock, TextWeight};

pub(crate) fn display_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/data-display.css")
}

crate::sdui::schema::impl_schema_render!(view Badge, Burger, Code, Divider, Indicator, NumberFormatter, QrCode, Tag, TextBlock);
crate::sdui::schema::impl_schema_render!(EmptyValue, MoneyValue, PhonePreview);
