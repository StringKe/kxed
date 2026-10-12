use super::accounts;
use crate::fly::FlyAccountPlugin;
use kxed_core::command::{Command, Output, Record};
use kxed_core::{AppCtx, AppErr};

#[derive(Command)]
#[command(
    name = "fly tenant create",
    plugin = FlyAccountPlugin,
    about = "Create a tenant; an existing tenant keeps its name"
)]
struct TenantCreate {
    #[arg(help = "Tenant id")]
    id: String,
    #[arg(help = "Display name")]
    name: String,
}

impl Command for TenantCreate {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let accounts = accounts(&ctx)?;
        let admin = accounts.require_admin()?;
        admin.create_tenant(&self.id, &self.name).await?;
        Ok(Record::new().field("tenant", self.id).into())
    }
}
