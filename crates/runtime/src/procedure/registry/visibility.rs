//! 依赖官方插件显式启用的内置 procedure 可见性门控：仅在对应插件启用了内置账户表能力时放行 `auth.*` 的暴露与调用。

use super::ProcedureDescriptor;
use std::sync::atomic::{AtomicUsize, Ordering};

/// 由可选插件能力按需激活的内置 procedure 前缀（如 `AuthPlugin::with_accounts` 激活的 `auth.login` 与 `auth.login_two_factor`）。
const PLUGIN_BUILTIN_PREFIXES: [&str; 1] = ["auth."];

static PLUGIN_BUILTINS_ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// 判断 procedure 名是否属于受 `plugin_builtins` 开关控制的官方插件内置 procedure。
pub(crate) fn is_plugin_builtin(name: &str) -> bool {
    PLUGIN_BUILTIN_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// 当前进程中是否存在显式激活 `plugin_builtins` 的运行中 `ProcedurePlugin`。
pub(crate) fn plugin_builtins_active() -> bool {
    PLUGIN_BUILTINS_ACTIVE.load(Ordering::Acquire) > 0
}

/// 在当前进程全局态下该 procedure 是否应被隐藏。
pub(crate) fn is_hidden_plugin_builtin(name: &str) -> bool {
    is_plugin_builtin(name) && !plugin_builtins_active()
}

/// 给定显式 `plugin_builtins` 开关时，判定某 procedure 是否应对外可见。
pub(crate) fn is_visible(descriptor: &ProcedureDescriptor, plugin_builtins: bool) -> bool {
    !descriptor.internal && (plugin_builtins || !is_plugin_builtin(descriptor.name))
}

/// `ProcedurePlugin` 持有的进程级激活守卫：在 `build` 时按需递增并在 `shutdown` 或 `Drop` 时自动递减，防止回滚与跨测试泄漏。
pub(crate) struct PluginBuiltinsGuard(bool);

impl PluginBuiltinsGuard {
    pub(crate) fn acquire(enabled: bool) -> Self {
        if enabled {
            PLUGIN_BUILTINS_ACTIVE.fetch_add(1, Ordering::AcqRel);
        }
        Self(enabled)
    }

    pub(crate) fn release(&mut self) {
        if std::mem::replace(&mut self.0, false) {
            PLUGIN_BUILTINS_ACTIVE.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

impl Drop for PluginBuiltinsGuard {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::{is_plugin_builtin, is_visible, PluginBuiltinsGuard, PLUGIN_BUILTINS_ACTIVE};
    use crate::procedure::{
        Access, Delivery, Position, ProcedureDescriptor, ProcedureGovernance, ProcedureKind,
    };
    use std::sync::atomic::Ordering;

    fn descriptor(name: &'static str, internal: bool) -> ProcedureDescriptor {
        ProcedureDescriptor {
            name,
            kind: ProcedureKind::Mutation,
            public: true,
            internal,
            stream: false,
            delivery: Delivery::Ordered,
            event: None,
            snapshot: None,
            http: None,
            bind: false,
            position: Position::Local,
            idempotent: false,
            recent_auth: None,
            access: Access::NONE,
            layers: &[],
            errors: &[],
            governance: ProcedureGovernance::DEFAULT,
            description: "",
            source: "test",
            input: || serde_json::Value::Null,
            output: || serde_json::Value::Null,
            fields: None,
        }
    }

    #[test]
    fn plugin_builtin_visibility_depends_on_the_explicit_switch() {
        assert!(is_plugin_builtin("auth.login"));
        assert!(is_plugin_builtin("auth.login_two_factor"));
        assert!(!is_plugin_builtin("session.current"));
        assert!(!is_plugin_builtin("orders.create"));

        let login = descriptor("auth.login", false);
        let orders = descriptor("orders.create", false);
        let hidden = descriptor("orders.sweep", true);

        assert!(!is_visible(&login, false));
        assert!(is_visible(&login, true));
        assert!(is_visible(&orders, false));
        assert!(is_visible(&orders, true));
        assert!(!is_visible(&hidden, false));
        assert!(!is_visible(&hidden, true));
    }

    #[test]
    fn plugin_builtins_guard_restores_reference_count_on_drop_and_release() {
        let before = PLUGIN_BUILTINS_ACTIVE.load(Ordering::Acquire);
        let disabled = PluginBuiltinsGuard::acquire(false);
        assert_eq!(PLUGIN_BUILTINS_ACTIVE.load(Ordering::Acquire), before);
        drop(disabled);

        let mut enabled = PluginBuiltinsGuard::acquire(true);
        assert!(PLUGIN_BUILTINS_ACTIVE.load(Ordering::Acquire) > before);
        enabled.release();
        enabled.release();
        assert_eq!(PLUGIN_BUILTINS_ACTIVE.load(Ordering::Acquire), before);
    }
}
