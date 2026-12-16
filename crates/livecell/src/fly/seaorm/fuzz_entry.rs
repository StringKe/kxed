//! `fly_table_cursor` 的入口：浏览器回传的 cursor 经 `CursorPlan::new` 解码、按列类型转换后写进 SQL 条件，这条路径只能经 crate 私有类型到达。

use super::{
    cursor::CursorStart, query::json_value, ColumnRule, DataScope, SeaOrmStore, StoreResult,
};
use crate::sdui::{SortDirection, TableGroup, TableQuery, TableSort};
use sea_orm::prelude::DateTimeUtc;
use sea_orm::{ColumnTrait, DatabaseConnection, DbBackend, ModelTrait, QueryTrait};

mod row {
    use sea_orm::entity::prelude::*;
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
    #[sea_orm(table_name = "kxed_fly_fuzz_rows")]
    #[serde(rename_all = "camelCase")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub team: String,
        pub score: i32,
        pub tag: Option<String>,
        pub starts_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

const SORTS: [row::Column; 4] = [
    row::Column::Score,
    row::Column::Tag,
    row::Column::StartsAt,
    row::Column::Team,
];

fn store() -> SeaOrmStore<row::Entity> {
    let rules = SORTS.map(|column| match column {
        row::Column::Team => ColumnRule::new(column).sortable().groupable(),
        _ => ColumnRule::new(column).sortable(),
    });
    SeaOrmStore::new(
        DatabaseConnection::default(),
        rules,
        |_| async { Ok(DataScope::global()) },
        |model| serde_json::to_value(model).unwrap_or_default(),
    )
    .expect("the fuzz store has distinct column rules")
}

/// 首字节的各位选排序方向、是否排序及排序列、是否按 team 分组与每页条数。
fn query(shape: u8, cursor: Option<String>) -> TableQuery {
    let direction = if shape & 1 == 0 {
        SortDirection::Ascending
    } else {
        SortDirection::Descending
    };
    let mut query = TableQuery::new()
        .cursor_pagination()
        .with_per_page(u32::from((shape >> 5) & 3) + 1);
    if shape & 2 != 0 {
        let column = SORTS[usize::from((shape >> 2) & 3)];
        query = query.with_sort(TableSort::new(column.json_key(), direction));
    }
    if shape & 16 != 0 {
        query = query.with_group(TableGroup::new(row::Column::Team.json_key(), direction));
    }
    query.set_cursor(cursor);
    query
}

/// 与 `cursor_rows` 相同地组装查询，并按三种后端生成 SQL，只差执行。
fn start(
    store: &SeaOrmStore<row::Entity>,
    shape: u8,
    cursor: Option<String>,
) -> StoreResult<CursorStart<row::Column>> {
    let query = query(shape, cursor);
    let mut select = store.query_for(&crate::Viewer::anonymous(), &query)?;
    let start = store.cursor_start(&query)?;
    start
        .plan
        .apply(QueryTrait::query(&mut select), start.values.clone());
    for backend in [DbBackend::Postgres, DbBackend::MySql, DbBackend::Sqlite] {
        select.build(backend);
    }
    Ok(start)
}

/// 首字节选查询形状，其余是 cursor token。任意 token 只能得到计划或错误；计划按原边界签发的游标必须能再被接受。
pub fn table_cursor(data: &[u8]) -> bool {
    let Some((&shape, token)) = data.split_first() else {
        return false;
    };
    let Ok(token) = std::str::from_utf8(token) else {
        return false;
    };
    let store = store();
    let Ok(planned) = start(&store, shape, Some(token.to_owned())) else {
        return false;
    };
    // 解码后重新编码可能变长（如 `1e300` 展开），超过上限时 finish 报错而不是签发。
    if let Ok(rows) = planned
        .plan
        .finish(Vec::<row::Model>::new(), |_| Vec::new())
    {
        for cursor in [rows.previous, rows.next].into_iter().flatten() {
            start(&store, shape, Some(cursor)).expect("a cursor issued for a page is accepted");
        }
    }
    true
}

fn model(id: i64, team: &str, tag: Option<&str>) -> row::Model {
    row::Model {
        id,
        team: team.to_owned(),
        score: 7,
        tag: tag.map(str::to_owned),
        starts_at: time_at(1_700_000_000 + id),
    }
}

fn time_at(seconds: i64) -> DateTimeUtc {
    DateTimeUtc(
        time::OffsetDateTime::from_unix_timestamp(seconds).expect("the seed time is in range"),
    )
}

/// 每种形状取首页签发的下一页游标作种子，覆盖主键、整数、可空文本、时间列与分组。
pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let store = store();
    let models = [model(1, "red", None), model(2, "blue", Some("b"))];
    let mut seeds = Vec::new();
    for shape in [0b000_0000u8, 0b000_0010, 0b000_0111, 0b001_1010] {
        let planned = start(&store, shape, None).expect("the first page plans");
        let rows = planned
            .plan
            .finish(models.to_vec(), |model| {
                planned
                    .columns
                    .iter()
                    .map(|column| json_value(&model.get(*column)))
                    .collect()
            })
            .expect("the first page finishes");
        let next = rows.next.expect("two rows span more than one page");
        let mut seed = vec![shape];
        seed.extend_from_slice(next.as_bytes());
        seeds.push(("fly_table_cursor", seed));
    }
    seeds
}
