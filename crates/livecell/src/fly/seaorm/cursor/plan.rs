use crate::fly::ResourceErrorKind::Invalid;
use crate::fly::{seaorm::StoreResult, ResourceError};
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
            query.per_page(),
            columns
                .iter()
                .map(|column| (&column.name, column.direction.as_str()))
                .collect::<Vec<_>>()
        ]);
        let (before, boundary) = match query.cursor() {
            None => (false, None),
            Some(token) => {
                if token.len() > 16_384 {
                    return Err(invalid().into());
                }
                let token: Value = serde_json::from_str(token).map_err(|_| invalid())?;
                if token.get("v") != Some(&json!(1)) || token.get("context") != Some(&context) {
                    return Err(invalid().into());
                }
                let before = token
                    .get("before")
                    .and_then(Value::as_bool)
                    .ok_or_else(invalid)?;
                let boundary = token
                    .get("position")
                    .and_then(Value::as_array)
                    .ok_or_else(invalid)?;
                if boundary.len() != columns.len()
                    || boundary
                        .iter()
                        .zip(&columns)
                        .any(|(value, column)| value.is_null() && !column.nullable)
                {
                    return Err(invalid().into());
                }
                (before, Some(boundary.clone()))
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

    /// SeaORM Cursor 只有统一排序方向；混合列方向与 nullable 列需要显式的字典序条件。
    pub fn apply(&self, query: &mut SelectStatement, values: Option<Vec<SqlValue>>) {
        query.clear_order_by().limit(self.limit as u64 + 1);
        for column in &self.columns {
            let ascending = (column.direction == SortDirection::Ascending) != self.before;
            query.order_by_with_nulls(
                column.reference.clone(),
                if ascending { Order::Asc } else { Order::Desc },
                if ascending {
                    NullOrdering::First
                } else {
                    NullOrdering::Last
                },
            );
        }
        let Some(values) = values else {
            return;
        };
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
        let token =
            json!({"v":1,"before":before,"position":position,"context":self.context}).to_string();
        if token.len() > 16_384 {
            return Err(ResourceError::builtin(Invalid, "fly-error-cursor-size").into());
        }
        Ok(Some(token))
    }
}

fn invalid() -> ResourceError {
    ResourceError::builtin(Invalid, "fly-error-cursor-query")
}
