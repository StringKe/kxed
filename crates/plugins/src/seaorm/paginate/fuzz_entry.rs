//! `seaorm_keyset_cursor` 的入口：客户端回传的 `after` 游标按排序列的字段类型转换后才写进 SQL 条件，这条路径只能经 crate 私有函数到达。

use super::keyset;
use kxed_core::Cursor;

mod row {
    use crate::seaorm::audit::DateTimeUtc;
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_seaorm_fuzz_rows")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub title: String,
        pub score: i32,
        pub token: Uuid,
        pub starts_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

const ORDERS: [&[row::Column]; 5] = [
    &[row::Column::Id],
    &[row::Column::StartsAt, row::Column::Id],
    &[row::Column::Title, row::Column::Score, row::Column::Id],
    &[row::Column::Token],
    &[
        row::Column::Score,
        row::Column::Title,
        row::Column::Token,
        row::Column::Id,
    ],
];

/// 首字节选排序列组合，其余是 `after` 的文本。被接受的边界值重新签发成游标后，能解开的都解回同一组值。
pub fn keyset_cursor(data: &[u8]) -> bool {
    let Some((order, token)) = data.split_first() else {
        return false;
    };
    let columns = ORDERS[usize::from(*order) % ORDERS.len()];
    let Ok(cursor) = std::str::from_utf8(token).map_err(drop).and_then(parse) else {
        return false;
    };
    let Ok(boundary) = keyset::boundary::<row::Entity>(&cursor, columns) else {
        return false;
    };
    let issued = Cursor::new(boundary.iter().map(keyset::json).collect());
    // 换算到 UTC 后年份超出四位的时刻写不成 RFC 3339，这样的边界值只能用一次。
    if let Ok(again) = keyset::boundary::<row::Entity>(&issued, columns) {
        assert_eq!(again, boundary, "{issued:?}");
    }
    true
}

fn parse(token: &str) -> Result<Cursor, ()> {
    Cursor::parse(token).map_err(drop)
}

pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let cursors = [
        (0_u8, serde_json::json!([42])),
        (1, serde_json::json!(["2026-10-13T08:30:00.5+00:00", 7])),
        (2, serde_json::json!(["kxed", 3, 9])),
        (
            3,
            serde_json::json!(["018f4e9a-7b1c-7c3e-9f00-000000000001"]),
        ),
    ];
    cursors
        .into_iter()
        .map(|(order, values)| {
            let serde_json::Value::Array(values) = values else {
                unreachable!("every seed is a JSON array");
            };
            let mut seed = vec![order];
            seed.extend_from_slice(Cursor::new(values).token().as_bytes());
            ("seaorm_keyset_cursor", seed)
        })
        .collect()
}
