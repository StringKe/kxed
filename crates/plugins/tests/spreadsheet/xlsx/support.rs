use kxed_plugins::spreadsheet::{ColumnFormat, ColumnSpec, TabularSchema};

pub fn ledger_schema() -> TabularSchema {
    TabularSchema::new("财务明细")
        .column(
            ColumnSpec::new("sku", "商品编码")
                .alias("SKU")
                .required()
                .width(18.0)
                .example("SKU-100")
                .description("唯一商品编码"),
        )
        .column(
            ColumnSpec::new("status", "状态")
                .allowed_values(["active", "paused", "archived"])
                .example("active"),
        )
        .column(
            ColumnSpec::new("amount", "含税金额")
                .format(ColumnFormat::Currency("¥".to_owned()))
                .required()
                .example("128.50"),
        )
        .column(
            ColumnSpec::new("rate", "毛利率")
                .format(ColumnFormat::Percent(2))
                .example("0.35"),
        )
        .column(
            ColumnSpec::new("biz_date", "业务日期")
                .format(ColumnFormat::Date)
                .example("2026-11-29"),
        )
        .note("请勿修改首行列名，金额保留两位小数。")
}

/// 构造一个声明超大未压缩体积的合法结构恶意 ZIP 头部，用于验证 Zip Bomb 预检不解压即可拦截。
pub fn forged_zip_bomb(declared_uncompressed: u32, declared_compressed: u32) -> Vec<u8> {
    let name = b"xl/worksheets/sheet1.xml";
    let payload = vec![0_u8; declared_compressed as usize];
    let mut buf = Vec::new();
    buf.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
    buf.extend_from_slice(&20_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&8_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u32.to_le_bytes());
    buf.extend_from_slice(&declared_compressed.to_le_bytes());
    buf.extend_from_slice(&declared_uncompressed.to_le_bytes());
    buf.extend_from_slice(&(name.len() as u16).to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(name);
    buf.extend_from_slice(&payload);

    let cd_offset = buf.len() as u32;
    buf.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
    buf.extend_from_slice(&20_u16.to_le_bytes());
    buf.extend_from_slice(&20_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&8_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u32.to_le_bytes());
    buf.extend_from_slice(&declared_compressed.to_le_bytes());
    buf.extend_from_slice(&declared_uncompressed.to_le_bytes());
    buf.extend_from_slice(&(name.len() as u16).to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u32.to_le_bytes());
    buf.extend_from_slice(&0_u32.to_le_bytes());
    buf.extend_from_slice(name);
    let cd_size = (buf.len() as u32) - cd_offset;

    buf.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&1_u16.to_le_bytes());
    buf.extend_from_slice(&1_u16.to_le_bytes());
    buf.extend_from_slice(&cd_size.to_le_bytes());
    buf.extend_from_slice(&cd_offset.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf
}
