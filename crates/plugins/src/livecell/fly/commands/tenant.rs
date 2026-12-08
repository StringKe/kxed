use super::accounts;
use crate::livecell::fly::admin::{check_names, check_tenant_id};
use crate::livecell::fly::FlyAccountPlugin;
use kxed_core::command::{Command, Output, Record};
use kxed_core::{AppCtx, AppErr};

/// 租户已存在而显示名与请求的不同：与已有租户冲突的 409。
const NAME_CONFLICT_CODE: &str = "fly_tenant_name_conflict";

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
    #[arg(help = "Preview tenant creation without modifying the database")]
    dry_run: bool,
}

impl Command for TenantCreate {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        check_tenant_id(&self.tenant)?;
        check_names(&[self.name.as_str()])?;
        let accounts = accounts(ctx)?;
        let admin = accounts.command_admin()?;
        if self.dry_run {
            let existing = admin.find_tenant(&self.tenant).await?;
            if let Some(tenant) = existing {
                if tenant.name != self.name {
                    return Err(AppErr::conflict(format!(
                        "tenant {} already exists with the name {:?}; nothing was changed",
                        tenant.id, tenant.name
                    ))
                    .with_code(NAME_CONFLICT_CODE));
                }
                return Ok(Record::new()
                    .field("dry_run", true)
                    .field("action", "would_create")
                    .field("tenant", tenant.id)
                    .field("name", tenant.name)
                    .field("would_create", false)
                    .note("dry-run: tenant already exists with the same name; no changes were made")
                    .into());
            }
            return Ok(Record::new()
                .field("dry_run", true)
                .field("action", "would_create")
                .field("tenant", self.tenant)
                .field("name", self.name)
                .field("would_create", true)
                .note("dry-run: no tenant was created")
                .into());
        }
        let created = admin.create_tenant(&self.tenant, &self.name).await?;
        // 输出回读到的名字：已有租户与并发的另一条命令都可能让它不是这次请求的那个。
        let tenant = admin.require_tenant(&self.tenant).await?;
        if tenant.name != self.name {
            return Err(AppErr::conflict(format!(
                "tenant {} already exists with the name {:?}; nothing was changed",
                tenant.id, tenant.name
            ))
            .with_code(NAME_CONFLICT_CODE));
        }
        Ok(Record::new()
            .field("tenant", tenant.id)
            .field("name", tenant.name)
            .field("created", created)
            .into())
    }
}
