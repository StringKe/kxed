//! `with_roles` 与 `with_operators` 的登记在 `config check` 与 start 里用同一个判定核对：不必执行 `with_panels` 回调，
//! 没有管理员角色的租户角色、空运维角色清单、不合规的名字、与租户角色同名和缺 `with_roles` 在两处给出同一条配置错误；能用的登记两处都放行。

use super::service::Directory;
use crate::{FlyAccountPlugin, FlyAccounts};
use kxed_core::plugin::{PluginRegistry, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_livecell_fly::account::{Operators, TenantRole, TenantRoles};
use kxed_plugin_auth::{AuthPlugin, MemoryAuthStore};
use kxed_plugin_session::SessionPlugin;
use std::sync::Arc;

struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[TenantRole::manager("admin"), TenantRole::new("member")];
}

struct Unmanaged;

impl TenantRoles for Unmanaged {
    const ROLES: &'static [TenantRole] = &[TenantRole::new("owner"), TenantRole::new("member")];
}

/// `roles` 选登记哪套租户角色。
#[derive(Clone, Copy)]
enum Registered {
    Roles,
    Unmanaged,
    Nothing,
}

fn accounts(operators: Option<Operators<'static>>, roles: Registered) -> Arc<FlyAccounts> {
    let accounts = FlyAccounts::new("/account", "/admin", Directory::default()).unwrap();
    let accounts = match roles {
        Registered::Roles => accounts.with_roles::<Roles>(),
        Registered::Unmanaged => accounts.with_roles::<Unmanaged>(),
        Registered::Nothing => accounts,
    };
    Arc::new(match operators {
        Some(operators) => accounts.with_operators(operators),
        None => accounts,
    })
}

fn auth(accounts: Arc<FlyAccounts>) -> AuthPlugin {
    AuthPlugin::new()
        .with_store(MemoryAuthStore::new(64).unwrap(), accounts)
        .with_sessions()
}

/// 与 host 的 `config check` 同样逐个取注册实例的 `check_config`。
fn preflight(accounts: Arc<FlyAccounts>) -> Result<(), String> {
    let mut registry = PluginRegistry::new();
    registry
        .register(SessionPlugin::new())
        .register(auth(accounts.clone()))
        .register(FlyAccountPlugin::new(accounts));
    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new())
        .with_published(registry.published());
    let errors: Vec<String> = registry
        .check_config(&probe)
        .into_iter()
        .filter_map(|checked| checked.err().map(|error| error.to_string()))
        .collect();
    match errors.is_empty() {
        true => Ok(()),
        false => Err(errors.join("; ")),
    }
}

async fn boot(accounts: Arc<FlyAccounts>) -> Result<(), String> {
    let booted = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .plugin(SessionPlugin::new())
        .plugin(auth(accounts.clone()))
        .plugin(FlyAccountPlugin::new(accounts))
        .boot()
        .await;
    match booted {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            Ok(())
        }
        Err(error) => {
            assert!(error.is_configuration(), "{error}");
            Err(error.to_string())
        }
    }
}

#[tokio::test]
async fn unusable_registrations_fail_the_config_check_and_the_boot_alike() {
    let usable = Operators {
        tenant: "ops",
        roles: &["operator"],
    };
    let cases: [(Option<Operators<'static>>, Registered, &str); 5] = [
        (
            None,
            Registered::Unmanaged,
            "names no manager role among [owner, member]",
        ),
        (
            Some(Operators {
                tenant: "ops",
                roles: &[],
            }),
            Registered::Roles,
            "Operators.roles is empty",
        ),
        (
            Some(Operators {
                tenant: "o/ps",
                roles: &["operator"],
            }),
            Registered::Roles,
            "`o/ps`",
        ),
        (
            Some(Operators {
                tenant: "ops",
                roles: &["admin"],
            }),
            Registered::Roles,
            "operator role `admin` is also a TenantRoles role",
        ),
        (
            Some(usable),
            Registered::Nothing,
            "with_operators needs with_roles",
        ),
    ];
    for (operators, roles, message) in cases {
        let expected = accounts(operators, roles).check_registration().unwrap_err();
        assert!(expected.contains(message), "{expected}");
        let checked =
            preflight(accounts(operators, roles)).expect_err("the config check rejects it");
        assert!(checked.contains(&expected), "{checked}");
        let booted = boot(accounts(operators, roles))
            .await
            .expect_err("the boot rejects it");
        assert!(booted.contains(&expected), "{booted}");
    }
    let registered = || accounts(Some(usable), Registered::Roles);
    preflight(registered()).expect("a usable registration passes the config check");
    boot(registered())
        .await
        .expect("a usable registration boots");
    let unregistered = || accounts(None, Registered::Nothing);
    preflight(unregistered()).expect("registering nothing passes the config check");
    boot(unregistered())
        .await
        .expect("registering nothing boots");
}

/// 运维范围可以取自运行期的值（例如配置节）：登记时复制一份，原来的字符串释放之后预检与启动照常核对。
#[tokio::test]
async fn operators_may_come_from_runtime_values() {
    let configured = || {
        let tenant = String::from("ops");
        let names = [String::from("operator")];
        let roles: Vec<&str> = names.iter().map(String::as_str).collect();
        let accounts = FlyAccounts::new("/account", "/admin", Directory::default()).unwrap();
        let operators = Operators {
            tenant: &tenant,
            roles: &roles,
        };
        Arc::new(accounts.with_roles::<Roles>().with_operators(operators))
    };
    preflight(configured()).expect("copied operators pass the config check");
    boot(configured()).await.expect("copied operators boot");
}
