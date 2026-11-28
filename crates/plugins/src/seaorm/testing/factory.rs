use crate::seaorm::AsConnection;
use sea_orm::{ActiveModelBehavior, ActiveModelTrait, DbErr, EntityTrait, IntoActiveModel};
use std::sync::atomic::{AtomicU64, Ordering};

type Active<F> = <<F as Factory>::Entity as EntityTrait>::ActiveModel;
type Stored<F> = <<F as Factory>::Entity as EntityTrait>::Model;
type Edit<F> = Box<dyn Fn(&mut Active<F>) + Send + Sync>;

/// 全部 factory 共用一个序号：同一个测试进程里不重复，拿它拼用户名、邮箱这类唯一列。
static SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// 一个实体的缺省测试数据。随机值由应用自己选库生成，框架只给序号。
/// ```
/// use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*, ActiveValue::Set};
/// use kxed_plugins::seaorm::testing::{factory, Factory};
///
/// #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
/// #[sea_orm(table_name = "users")]
/// pub struct Model {
///     #[sea_orm(primary_key)]
///     pub id: i64,
///     pub name: String,
///     pub suspended: bool,
/// }
/// #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
/// pub enum Relation {}
/// impl ActiveModelBehavior for ActiveModel {}
///
/// struct UserFactory;
///
/// impl Factory for UserFactory {
///     type Entity = Entity;
///
///     fn definition(n: u64) -> ActiveModel {
///         ActiveModel {
///             name: Set(format!("user-{n}")),
///             suspended: Set(false),
///             ..Default::default()
///         }
///     }
/// }
///
/// let users = factory::<UserFactory>()
///     .count(3)
///     .with(|user| user.suspended = Set(true))
///     .make();
/// assert_eq!(users.len(), 3);
/// assert_ne!(users[0].name, users[1].name);
/// ```
pub trait Factory: 'static {
    type Entity: EntityTrait;

    /// `n` 从 1 开始，在本进程的全部 factory 之间递增，不重复。
    fn definition(n: u64) -> <Self::Entity as EntityTrait>::ActiveModel;
}

/// `F` 的构造器，缺省造一条。
pub fn factory<F: Factory>() -> FactoryBuilder<F> {
    FactoryBuilder {
        count: 1,
        edits: Vec::new(),
    }
}

pub struct FactoryBuilder<F: Factory> {
    count: usize,
    edits: Vec<Edit<F>>,
}

impl<F: Factory> FactoryBuilder<F> {
    /// [`Self::make`] 与 [`Self::create`] 造多少条。
    pub fn count(mut self, count: usize) -> Self {
        self.count = count;
        self
    }

    /// 在 `definition` 的结果上改几个字段；可以多次调用，按调用顺序应用到每一条。
    pub fn with(mut self, edit: impl Fn(&mut Active<F>) + Send + Sync + 'static) -> Self {
        self.edits.push(Box::new(edit));
        self
    }

    /// 只构造，不写库。
    pub fn make(&self) -> Vec<Active<F>> {
        (0..self.count).map(|_| self.make_one()).collect()
    }

    fn make_one(&self) -> Active<F> {
        let mut model = F::definition(SEQUENCE.fetch_add(1, Ordering::Relaxed));
        for edit in &self.edits {
            edit(&mut model);
        }
        model
    }

    /// 逐条 `ActiveModel::insert`：经过 `ActiveModelBehavior`，审计实体照常盖章。`db` 可以是连接或事务。
    /// # Errors
    /// 任一条写入失败时返回错误，此前写入的行留在库里（在事务里调用时随事务处理）。
    pub async fn create(&self, db: &impl AsConnection) -> Result<Vec<Stored<F>>, DbErr>
    where
        Stored<F>: IntoActiveModel<Active<F>>,
        Active<F>: ActiveModelBehavior + Send,
    {
        let db = db.as_connection();
        let mut stored = Vec::with_capacity(self.count);
        for _ in 0..self.count {
            stored.push(self.make_one().insert(db).await?);
        }
        Ok(stored)
    }

    /// 写入一条并返回它，不看 [`Self::count`]。
    /// # Errors
    /// 写入失败时返回错误。
    pub async fn create_one(&self, db: &impl AsConnection) -> Result<Stored<F>, DbErr>
    where
        Stored<F>: IntoActiveModel<Active<F>>,
        Active<F>: ActiveModelBehavior + Send,
    {
        self.make_one().insert(db.as_connection()).await
    }
}
