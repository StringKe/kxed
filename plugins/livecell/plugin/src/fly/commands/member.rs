use super::{account_error_of, accounts, user_id};
use crate::fly::FlyAccountPlugin;
use kxed_core::command::{Command, Output, Record};
use kxed_core::{AppCtx, AppErr};

#[derive(Command)]
#[command(
    name = "fly member add",
    plugin = FlyAccountPlugin,
    about = "Add an account to a tenant; an existing member keeps its role, so remove it first to change the role"
)]
struct MemberAdd {
    #[arg(help = "Login username")]
    username: String,
    #[arg(help = "Tenant id")]
    tenant: String,
    #[arg(help = "Member role")]
    role: String,
}

impl Command for MemberAdd {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(&ctx)?;
        let admin = accounts.require_admin()?;
        let user = user_id(admin, &self.username).await?;
        admin
            .add_member(user, &self.tenant, &self.role)
            .await
            .map_err(account_error_of)?;
        Ok(Record::new()
            .field("user", user)
            .field("tenant", self.tenant)
            .field("role", self.role)
            .into())
    }
}

#[derive(Command)]
#[command(
    name = "fly member remove",
    destructive,
    plugin = FlyAccountPlugin,
    about = "Remove an account from a tenant; its sessions under that tenant end at their next check"
)]
struct MemberRemove {
    #[arg(help = "Login username")]
    username: String,
    #[arg(help = "Tenant id")]
    tenant: String,
}

impl Command for MemberRemove {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(&ctx)?;
        let admin = accounts.require_admin()?;
        let user = user_id(admin, &self.username).await?;
        admin
            .remove_member(user, &self.tenant)
            .await
            .map_err(account_error_of)?;
        Ok(Record::new()
            .field("user", user)
            .field("tenant", self.tenant)
            .field("removed", true)
            .into())
    }
}

#[derive(Command)]
#[command(
    name = "fly member show",
    plugin = FlyAccountPlugin,
    about = "Show the role of an account in a tenant"
)]
struct MemberShow {
    #[arg(help = "Login username")]
    username: String,
    #[arg(help = "Tenant id")]
    tenant: String,
}

impl Command for MemberShow {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(&ctx)?;
        let admin = accounts.require_admin()?;
        let user = user_id(admin, &self.username).await?;
        let role = admin
            .role(user, &self.tenant)
            .await
            .map_err(account_error_of)?
            .ok_or_else(|| {
                AppErr::not_found(format!(
                    "user {} is not a member of tenant {}",
                    self.username, self.tenant
                ))
            })?;
        Ok(Record::new()
            .field("user", user)
            .field("tenant", self.tenant)
            .field("role", role)
            .into())
    }
}
