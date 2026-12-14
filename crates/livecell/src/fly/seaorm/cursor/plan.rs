use crate::fly::ResourceErrorKind::Invalid;
use crate::fly::{seaorm::StoreResult, ResourceError};
use crate::sdui::table::records::CursorToken;
use crate::sdui::{SortDirection, TableQuery};
use sea_orm::{
    sea_query::{DynIden, Expr, ExprTrait, NullOrdering, SelectStatement},
    ColumnTrait, Condition, Order, Value as SqlValue,
};
use serde_json::{json, Value};

pub(crate) struct CursorColumn {
    name: String,
    reference: (DynIden, DynIden),
    direction: SortDirection,
    nullable: bool,
}

impl CursorColumn {
    pub fn new<C: ColumnTrait>(
        column: C,
        name: impl Into<String>,
        direction: SortDirection,
    ) -> Self {
        Self {
            name: name.into(),
            reference: column.as_column_ref(),
            direction,
            nullable: column.def().is_null(),
        }
    }
}

pub(crate) struct CursorRows<M> {
    pub models: Vec<M>,
    pub previous: Option<String>,
    pub next: Option<String>,
}

pub(crate) struct CursorPlan {
    columns: Vec<CursorColumn>,
    context: Value,
    boundary: Option<Vec<Value>>,
    before: bool,
    limit: usize,
}

impl CursorPlan {
    pub fn new(query: &TableQuery, source: Value, columns: Vec<CursorColumn>) -> StoreResult<Self> {
        let context = json!([
            source,
            query.search(),
            query.column_searches(),
            query.filters(),
            query.conditions(),
            query.filter_match(),
            query.per_page(),
            columns
                .iter()
                .map(|column| (&column.name, column.direction.as_str()))
                .collect::<Vec<_>>()
        ]);
        let (before, boundary) = match query.cursor() {
            None => (false, None),
            Some(token) => {
                let CursorToken { before, position } =
                    CursorToken::decode(token, &context).map_err(|_| invalid())?;
                if position.len() != columns.len()
                    || position
                        .iter()
                        .zip(&columns)
                        .any(|(value, column)| value.is_null() && !column.nullable)
                {
                    return Err(invalid().into());
                }
                (before, Some(position))
            }
        };
        Ok(Self {
            columns,
            context,
            boundary,
            before,
            limit: query.per_page() as usize,
        })
    }

    pub fn boundary(&self) -> Option<&[Value]> {
        self.boundary.as_deref()
    }

    /// 非空列不附加 `NULLS FIRST/LAST`（避免 MySQL/TiDB 生成 `col IS NULL` 表达式排序破坏索引）；
    /// 全部非空且同方向时使用行值比较 `(c1, c2) < (v1, v2)` 走复合索引精确 seek，其余场景回退字典序 OR 并附首列范围下推。
    pub fn apply(&self, query: &mut SelectStatement, values: Option<Vec<SqlValue>>) {
        query.clear_order_by().limit(self.limit as u64 + 1);
        for column in &self.columns {
            let ascending = (column.direction == SortDirection::Ascending) != self.before;
            let order = if ascending { Order::Asc } else { Order::Desc };
            if column.nullable {
                query.order_by_with_nulls(
                    column.reference.clone(),
                    order,
                    if ascending {
                        NullOrdering::First
                    } else {
                        NullOrdering::Last
                    },
                );
            } else {
                query.order_by(column.reference.clone(), order);
            }
        }
        let Some(values) = values else {
            return;
        };
        if self.columns.is_empty() {
            return;
        }
        let first_ascending =
            (self.columns[0].direction == SortDirection::Ascending) != self.before;
        let all_non_null = self.columns.iter().all(|column| !column.nullable)
            && values.iter().all(|value| *value != value.as_null());
        let uniform_direction = self.columns.iter().all(|column| {
            ((column.direction == SortDirection::Ascending) != self.before) == first_ascending
        });
        if all_non_null && uniform_direction {
            let predicate = if self.columns.len() == 1 {
                let expr = Expr::col(self.columns[0].reference.clone());
                let value = values.into_iter().next().expect("single cursor value");
                if first_ascending {
                    expr.gt(value)
                } else {
                    expr.lt(value)
                }
            } else {
                let lhs = Expr::tuple(
                    self.columns
                        .iter()
                        .map(|column| Expr::col(column.reference.clone())),
                );
                let rhs = Expr::tuple(values.into_iter().map(Expr::val));
                if first_ascending {
                    lhs.gt(rhs)
                } else {
                    lhs.lt(rhs)
                }
            };
            query.and_where(predicate);
            return;
        }
        // 回退字典序 OR 时若首列非空，附加前导范围谓词让优化器至少能对首列做索引范围扫描。
        if self.columns.len() > 1 && !self.columns[0].nullable && values[0] != values[0].as_null() {
            let first_expr = Expr::col(self.columns[0].reference.clone());
            let bound = if first_ascending {
                first_expr.gte(values[0].clone())
            } else {
                first_expr.lte(values[0].clone())
            };
            query.and_where(bound);
        }
        let mut boundary = Condition::any();
        let mut prefix = Condition::all();
        for (column, value) in self.columns.iter().zip(values) {
            let expr = Expr::col(column.reference.clone());
            let ascending = (column.direction == SortDirection::Ascending) != self.before;
            let is_null = value == value.as_null();
            let after = if is_null {
                if ascending {
                    expr.clone().is_not_null()
                } else {
                    Expr::val(false)
                }
            } else if ascending {
                expr.clone().gt(value.clone())
            } else if column.nullable {
                expr.clone().lt(value.clone()).or(expr.clone().is_null())
            } else {
                expr.clone().lt(value.clone())
            };
            boundary = boundary.add(prefix.clone().add(after));
            prefix = prefix.add(if is_null {
                expr.is_null()
            } else {
                expr.eq(value)
            });
        }
        query.cond_where(boundary);
    }

    pub fn finish<M>(
        &self,
        mut models: Vec<M>,
        position: impl Fn(&M) -> Vec<Value>,
    ) -> StoreResult<CursorRows<M>> {
        let more = models.len() > self.limit;
        models.truncate(self.limit);
        if self.before {
            models.reverse();
        }
        let previous = if (self.before && more) || (!self.before && self.boundary.is_some()) {
            self.encode(
                true,
                models
                    .first()
                    .map(&position)
                    .or_else(|| self.boundary.clone()),
            )?
        } else {
            None
        };
        let next = if (!self.before && more) || (self.before && self.boundary.is_some()) {
            self.encode(
                false,
                models
                    .last()
                    .map(position)
                    .or_else(|| self.boundary.clone()),
            )?
        } else {
            None
        };
        Ok(CursorRows {
            models,
            previous,
            next,
        })
    }

    fn encode(&self, before: bool, position: Option<Vec<Value>>) -> StoreResult<Option<String>> {
        let Some(position) = position else {
            return Ok(None);
        };
        CursorToken::encode(before, position, &self.context)
            .map(Some)
            .map_err(|_| ResourceError::builtin(Invalid, "fly-error-cursor-size").into())
    }
}

fn invalid() -> ResourceError {
    ResourceError::builtin(Invalid, "fly-error-cursor-query")
}
