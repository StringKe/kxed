//! 演示数据：店铺租户、演示账号与 90 天的店铺数据。服务进程每次启动都由 `ResetDemo` 执行一次，清空店铺表后按 `plan` 重写，演示账号的密码与两步验证一并复原；`db seed` 执行同一个 seeder。

pub mod catalog;
pub mod plan;

use crate::roles;
use crate::shop::entity::{
    category, coupon, customer, order, order_event, order_line, product, setting, sku, stock_move,
};
use crate::shop::{now, settings, DEMO_PASSWORD, DEMO_USERNAME, TENANT, TENANT_NAME};
use kxed::config::SecretString;
use kxed::plugin::{Plugin, PluginDeclaration, PluginResult, PluginRun};
use kxed::plugins::livecell::fly::account::NewAccount;
use kxed::plugins::livecell::{FlyAdmin, FlyDatabaseAccountPlugin};
use kxed::plugins::seaorm::sea_orm::{
    ActiveModelTrait, ConnectionTrait, DbErr, EntityTrait, IntoActiveModel,
};
use kxed::plugins::seaorm::{Seed, Seeder, Seeders};
use kxed::prelude::*;

pub struct DemoSeeder;

impl Seeder for DemoSeeder {
    /// 账户管理面用自己的连接写入，先写完账户再取 `seed.db()`，否则 SQLite 的写锁会让管理面等到超时。
    async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
        demo_account(seed.ctx().fly_accounts()?.admin()?).await?;
        let db = seed.db().await?;
        write(db, plan::plan(now())).await?;
        Ok(())
    }
}

pub async fn demo_account(admin: FlyAdmin<'_>) -> Result<(), AppErr> {
    admin.create_tenant(TENANT, TENANT_NAME).await?;
    let id = match admin.find_user_id(DEMO_USERNAME).await? {
        Some(id) => {
            admin
                .set_password(id, SecretString::from(DEMO_PASSWORD))
                .await?;
            admin.reset_totp(id).await?;
            admin.set_disabled(id, false).await?;
            id
        }
        None => {
            let account = NewAccount {
                username: DEMO_USERNAME,
                display_name: "演示店长",
                password: DEMO_PASSWORD,
            };
            admin.create_user(account).await?
        }
    };
    if admin.find_role_in_tenant(id, TENANT).await?.is_none() {
        admin.add_member_in_tenant(id, TENANT, roles::OWNER).await?;
    }
    Ok(())
}

async fn insert_all<A>(db: &impl ConnectionTrait, rows: Vec<A>) -> Result<(), DbErr>
where
    A: ActiveModelTrait + Send,
{
    let mut rows = rows.into_iter().peekable();
    while rows.peek().is_some() {
        let chunk: Vec<A> = rows.by_ref().take(200).collect();
        <A::Entity as EntityTrait>::insert_many(chunk)
            .exec_without_returning(db)
            .await?;
    }
    Ok(())
}

fn active<M: IntoActiveModel<A>, A: ActiveModelTrait>(models: Vec<M>) -> Vec<A> {
    models
        .into_iter()
        .map(IntoActiveModel::into_active_model)
        .collect()
}

/// 按外键依赖倒序清空，再顺序写入；主键取 `plan` 给出的固定值，订单号与商品编码每次相同。
async fn write(db: &impl ConnectionTrait, plan: plan::Plan) -> Result<(), DbErr> {
    stock_move::Entity::delete_many().exec(db).await?;
    order_event::Entity::delete_many().exec(db).await?;
    order_line::Entity::delete_many().exec(db).await?;
    order::Entity::delete_many().exec(db).await?;
    customer::Entity::delete_many().exec(db).await?;
    sku::Entity::delete_many().exec(db).await?;
    product::Entity::delete_many().exec(db).await?;
    category::Entity::delete_many().exec(db).await?;
    coupon::Entity::delete_many().exec(db).await?;
    setting::Entity::delete_many().exec(db).await?;
    insert_all(db, active::<_, category::ActiveModel>(plan.categories)).await?;
    insert_all(db, active::<_, product::ActiveModel>(plan.products)).await?;
    insert_all(db, active::<_, sku::ActiveModel>(plan.skus)).await?;
    insert_all(db, active::<_, customer::ActiveModel>(plan.customers)).await?;
    insert_all(db, active::<_, order::ActiveModel>(plan.orders)).await?;
    insert_all(db, active::<_, order_line::ActiveModel>(plan.lines)).await?;
    insert_all(db, active::<_, order_event::ActiveModel>(plan.events)).await?;
    insert_all(db, active::<_, stock_move::ActiveModel>(plan.moves)).await?;
    settings::defaults().into_active_model().insert(db).await?;
    Ok(())
}

/// 服务进程启动时重置演示数据：容器每次冷启动磁盘为空，用户改过的数据也在重启后复原。
pub struct ResetDemo;

impl Plugin for ResetDemo {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<FlyDatabaseAccountPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let app = AppCtx::new(ctx.app_state());
        let seeders = ctx.require_state::<Seeders>()?;
        seeders
            .run(&app, None)
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}
