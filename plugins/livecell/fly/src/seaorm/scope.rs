use sea_orm::{ColumnTrait, Condition, EntityTrait, Value};

/// 固定归属同时约束读取、写入与新建，客户端不能用表单修改归属列。
#[derive(Clone)]
pub struct DataScope<E: EntityTrait> {
    pub(super) condition: Condition,
    pub(super) fixed: Vec<(E::Column, Value)>,
}

impl<E: EntityTrait> DataScope<E> {
    pub fn global() -> Self {
        Self {
            condition: Condition::all(),
            fixed: Vec::new(),
        }
    }

    pub fn tenant(column: E::Column, value: impl Into<Value>) -> Self {
        Self::global().bind(column, value)
    }

    pub fn bind(mut self, column: E::Column, value: impl Into<Value>) -> Self {
        let value = value.into();
        self.condition = self.condition.add(column.eq(value.clone()));
        self.fixed.push((column, value));
        self
    }

    pub fn restrict(mut self, condition: Condition) -> Self {
        self.condition = self.condition.add(condition);
        self
    }
}
