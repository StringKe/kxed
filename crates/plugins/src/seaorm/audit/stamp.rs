use super::{Audited, DateTimeUtc};
use kxed_core::audit::{current_actor, ActorIdValue};
use sea_orm::{ActiveModelTrait, DbErr, EntityName, Value};
use std::time::{SystemTime, UNIX_EPOCH};

/// 应用时钟截到微秒，与三种后端时刻列的精度一致，写入后读回的值与写入值相等。
pub fn now() -> DateTimeUtc {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let micros = i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX);
    from_micros(micros)
}

/// 毫秒或微秒整数还原成时刻；超出 `time` 支持的时间范围时退回 epoch。
pub fn from_micros(micros: i64) -> DateTimeUtc {
    DateTimeUtc::from_unix_timestamp_nanos(i128::from(micros) * 1_000)
        .unwrap_or(DateTimeUtc::UNIX_EPOCH)
}

/// insert 写 created_* 与 updated_* 并把 deleted_* 置 NULL；update 只写 updated_*，调用方对 created_* 与 deleted_* 的赋值不进入 SET。
pub fn before_save<A>(model: A, insert: bool) -> Result<A, DbErr>
where
    A: ActiveModelTrait,
    A::Entity: Audited,
{
    let stamp = Stamped::current::<A::Entity>()?;
    if insert {
        stamp.insert(model)
    } else {
        stamp.update(model)
    }
}

/// `ActiveModel::delete` 一律拒绝，删除改用 `soft_delete` 或 `force_delete`。
pub fn before_delete<A>(_model: A) -> Result<A, DbErr>
where
    A: ActiveModelTrait,
    A::Entity: Audited,
{
    Err(DbErr::Custom(format!(
        "audited table {} is deleted through audit::soft_delete or audit::force_delete",
        A::Entity::default().table_name()
    )))
}

/// 同一次写入的时刻与操作者，保证一条语句里的 updated_* 与 deleted_* 取同一个值。
pub(super) struct Stamped {
    at: Value,
    id: Value,
    actor_type: Value,
}

impl Stamped {
    pub(super) fn current<E: Audited>() -> Result<Self, DbErr> {
        let stamp = current_actor()
            .stamp(E::ID.actor_id_kind())
            .map_err(|error| DbErr::Custom(format!("audit actor: {error}")))?;
        let id = match stamp.id {
            ActorIdValue::Int(id) => Value::from(id),
            ActorIdValue::Uuid(id) => Value::from(id),
            ActorIdValue::Text(id) => Value::from(id.to_string()),
        };
        Ok(Self {
            at: Value::from(now()),
            id,
            actor_type: Value::from(stamp.actor_type.to_string()),
        })
    }

    pub(super) fn values(&self) -> [Value; 3] {
        [self.at.clone(), self.id.clone(), self.actor_type.clone()]
    }

    pub(super) fn nulls(&self) -> [Value; 3] {
        [
            self.at.as_null(),
            self.id.as_null(),
            self.actor_type.as_null(),
        ]
    }

    pub(super) fn insert<A>(&self, mut model: A) -> Result<A, DbErr>
    where
        A: ActiveModelTrait,
        A::Entity: Audited,
    {
        let columns = <A::Entity as Audited>::COLUMNS;
        let assignments = columns
            .created()
            .into_iter()
            .zip(self.values())
            .chain(columns.updated().into_iter().zip(self.values()))
            .chain(columns.deleted().into_iter().zip(self.nulls()));
        for (column, value) in assignments {
            model.try_set(column, value)?;
        }
        Ok(model)
    }

    fn update<A>(&self, mut model: A) -> Result<A, DbErr>
    where
        A: ActiveModelTrait,
        A::Entity: Audited,
    {
        let columns = <A::Entity as Audited>::COLUMNS;
        for column in columns.created().into_iter().chain(columns.deleted()) {
            model.not_set(column);
        }
        for (column, value) in columns.updated().into_iter().zip(self.values()) {
            model.try_set(column, value)?;
        }
        Ok(model)
    }
}
