use crate::auth::engine::filter::{filter_plan_to_sea_query, SqlFilterPlan};
use crate::proptest_support::Rng;
use kxed_core::auth::{AttrType, AttrValue, ColumnMapping, FilterExpr, FilterOp, FilterPlan};
use sea_orm::sea_query::{Alias, Query, SqliteQueryBuilder};
use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
use std::collections::BTreeSet;

fn expression(rng: &mut Rng, depth: usize) -> FilterExpr {
    let n = rng.range(0, 8) as i64 - 4;
    match rng.usize(if depth == 0 { 8 } else { 12 }) {
        0 => FilterExpr::is_not_null("score"),
        1 => FilterExpr::In {
            column: "score".into(),
            values: (0..rng.range(0, 4))
                .map(|i| AttrValue::Int(n + i as i64))
                .collect(),
        },
        2 => FilterExpr::ne("score", n),
        3 => FilterExpr::eq("score", n),
        4..=7 => {
            use FilterOp::{Gt, Gte, Lt, Lte};
            FilterExpr::compare("score", *rng.choose(&[Gt, Gte, Lt, Lte]), n)
        }
        8 | 9 => FilterExpr::Not(Box::new(expression(rng, depth - 1))),
        _ => {
            let terms = (0..rng.range(0, 3))
                .map(|_| expression(rng, depth - 1))
                .collect();
            if rng.bool() {
                FilterExpr::And(terms)
            } else {
                FilterExpr::Or(terms)
            }
        }
    }
}

fn matches_score(expr: &FilterExpr, score: Option<i64>) -> bool {
    match expr {
        FilterExpr::Compare {
            op,
            value: AttrValue::Int(n),
            ..
        } => match op {
            FilterOp::Eq => score == Some(*n),
            FilterOp::Ne => score != Some(*n),
            FilterOp::Lt => score.is_some_and(|v| v < *n),
            FilterOp::Lte => score.is_some_and(|v| v <= *n),
            FilterOp::Gt => score.is_some_and(|v| v > *n),
            FilterOp::Gte => score.is_some_and(|v| v >= *n),
        },
        FilterExpr::In { values, .. } => score.is_some_and(|v| values.contains(&AttrValue::Int(v))),
        FilterExpr::IsNotNull { .. } => score.is_some(),
        FilterExpr::And(terms) => terms.iter().all(|t| matches_score(t, score)),
        FilterExpr::Or(terms) => terms.iter().any(|t| matches_score(t, score)),
        FilterExpr::Not(term) => !matches_score(term, score),
        other => panic!("unexpected generated expression: {other:?}"),
    }
}

#[tokio::test]
async fn nullable_sql_negation_matches_nested_boolean_filters() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    db.execute_unprepared("CREATE TABLE scores (id INTEGER PRIMARY KEY, score INTEGER)")
        .await
        .unwrap();
    let scores = [None, Some(-4), Some(-1), Some(0), Some(2), Some(4), Some(9)];
    for (id, score) in scores.iter().enumerate() {
        let stmt = Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "INSERT INTO scores (id, score) VALUES (?, ?)",
            [(id as i64).into(), (*score).into()],
        );
        db.execute_raw(stmt).await.unwrap();
    }
    let mapping = [ColumnMapping::new("score", "score", AttrType::Long, true)];
    let mut rng = Rng::new(0xa6c5_f182);
    for _ in 0..192 {
        let term = expression(&mut rng, 4);
        let expr = FilterExpr::Not(Box::new(term));
        let expected = scores
            .iter()
            .enumerate()
            .filter(|(_, v)| matches_score(&expr, **v))
            .map(|(id, _)| id as i64)
            .collect::<BTreeSet<_>>();
        let plan = FilterPlan::Filter(expr);
        let SqlFilterPlan::Condition(cond) = filter_plan_to_sea_query(&plan, &mapping).unwrap()
        else {
            panic!("expected SQL condition for {plan:?}")
        };
        let (sql, values) = Query::select()
            .column(Alias::new("id"))
            .from(Alias::new("scores"))
            .cond_where(cond)
            .build(SqliteQueryBuilder);
        let rows = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                &sql,
                values.0,
            ))
            .await
            .unwrap();
        let actual = rows
            .iter()
            .map(|row| row.try_get::<i64>("", "id").unwrap())
            .collect::<BTreeSet<_>>();
        assert_eq!(actual, expected, "{plan:?}: {sql}");
    }
}
