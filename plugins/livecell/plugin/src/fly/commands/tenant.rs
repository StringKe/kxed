use super::accounts;
use crate::fly::admin::{check_names, check_tenant_id};
use crate::fly::FlyAccountPlugin;
use kxed_core::command::{Command, Output, Record};
use kxed_core::{AppCtx, AppErr};

/// 请求的显示名与已有租户的不同时 `AppErr` 的 code。
const NAME_MISMATCH_CODE: &str = "fly_tenant_name_mismatch";

#[derive(Command)]
#[command(
    name = "fly tenant create",
    owners = [FlyAccountPlugin],
    about = "Create a tenant; an existing tenant with the same name is left as it is, a different name is refused"
)]
struct TenantCreate {
    #[arg(help = "Tenant id")]
    tenant: String,
    #[arg(help = "Display name")]
    name: String,
}

impl Command for TenantCreate {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        check_tenant_id(&self.tenant)?;
        check_names(&[self.name.as_str()])?;
        let accounts = accounts(ctx)?;
        let admin = accounts.admin()?;
        let before = admin.find_tenant(&self.tenant).await?;
        if before.is_none() {
            admin.create_tenant(&self.tenant, &self.name).await?;
            super::record("tenant.create", None, Some(&self.tenant), None);
        }
        // 输出回读到的名字：已有租户与并发的另一条命令都可能让它不是这次请求的那个。
        let tenant = admin.require_tenant(&self.tenant).await?;
        if tenant.name != self.name {
            return Err(AppErr::conflict(format!(
                "tenant {} already exists with the name {:?}; nothing was changed",
                tenant.id, tenant.name
            ))
            .with_code(NAME_MISMATCH_CODE));
        }
        Ok(Record::new()
            .field("tenant", tenant.id)
            .field("name", tenant.name)
            .field("created", before.is_none())
            .into())
    }
}
