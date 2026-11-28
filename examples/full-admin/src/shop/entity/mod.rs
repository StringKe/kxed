//! 电商后台的表。金额一律按分存整数，页面上除以 100 显示成元；时间是 UTC。

pub mod category;
pub mod coupon;
pub mod customer;
pub mod order;
pub mod order_event;
pub mod order_line;
pub mod product;
pub mod setting;
pub mod sku;
pub mod stock_move;
