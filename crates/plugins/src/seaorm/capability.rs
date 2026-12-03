use kxed_core::plugin::PluginCapability;
use kxed_core::{AppCtx, AppErr, StatusCode};

const PROCESS_LOCAL: &str = "the database is process-local (an in-memory SQLite database); a command process cannot see the serving process's data";

/// 启动时从连接与配置得出的数据库事实；handler 经 `ctx.db_dialect()` 读方言，命令经 [`DatabaseCapability::require_shared`] 判定。
pub struct DatabaseCapability {
    pub(crate) dialect: kxed_core::audit::SqlDialect,
    pub(crate) process_local: bool,
}

impl DatabaseCapability {
    pub fn dialect(&self) -> kxed_core::audit::SqlDialect {
        self.dialect
    }

    /// SQLite 内存库只在本进程内：另一个进程按同一个 `database.url` 连到的是它自己的空库。
    pub fn is_process_local(&self) -> bool {
        self.process_local
    }

    /// 运维命令在读写数据库之前调用：库只在进程内时命令进程看不到服务进程的数据，以 503（退出码 69）拒绝，不在空库上报成功。
    /// 没有注册 `SeaOrmPlugin` 时无从判定，返回 `Ok`。
    pub fn require_shared(ctx: &AppCtx) -> Result<(), AppErr> {
        match ctx.state::<Self>() {
            Some(database) if database.process_local => {
                Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, PROCESS_LOCAL))
            }
            _ => Ok(()),
        }
    }
}

impl PluginCapability for DatabaseCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("SeaOrmPlugin::new()", "seaorm"),
    );
}
