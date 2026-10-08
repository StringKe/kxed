use crate::assembly::DefaultAssembly;
use crate::plugin::{Plugin, PluginId, ProcessLocalProbe};
use crate::runtime::RuntimeConfigParts;
use crate::App;
use kxed_core::ProcessTopology;

impl App {
    /// 与 start 同一判定：注册实例报 [`Plugin::check_config`]、只声明的类型报 [`Plugin::check_type_config`]，再报进程内实现面，
    /// 后者交给同一个 `check_process_local`。集群与否取 seeds，与 Fabric 启动时的判定同源；运行期才被别人加入的进程不在预检范围。
    pub(super) fn plugin_errors(
        &self,
        parts: RuntimeConfigParts,
        registered: Vec<PluginId>,
    ) -> Vec<String> {
        let topology = if parts.fabric.starts_clustered() {
            ProcessTopology::cluster()
        } else {
            ProcessTopology::single_process()
        };
        kxed_fabric::allowed_process_local(&parts.repository)
            .unwrap_or_default()
            .into_iter()
            .for_each(|surface| topology.allow_process_local(surface));
        let probe = ProcessLocalProbe::new(parts.repository, registered).with_http_body_limit(
            kxed_core::HttpBodyLimit::new(parts.server.limits.http_max_body_bytes),
        );
        let task =
            DefaultAssembly::task_plugin(parts.task, parts.task_storage, self.task_store.clone());
        let instances = self.plugins.ids();
        let declared_only = self
            .declared_plugins
            .iter()
            .filter(|declared| !instances.contains(&declared.id))
            .map(|declared| (declared.check)(&probe));
        let config = std::iter::once(Plugin::check_config(&task, &probe))
            .chain(self.plugins.check_config(&probe))
            .chain(declared_only)
            .filter_map(|checked| checked.err().map(|error| error.to_string()));
        let process_local = std::iter::once(Plugin::process_local_surfaces(&task, &probe))
            .chain(self.plugins.process_local_surfaces(&probe))
            .filter_map(|surfaces| {
                surfaces
                    .and_then(|uses| topology.check_process_local(&uses))
                    .err()
                    .map(|error| error.to_string())
            });
        config.chain(process_local).collect()
    }
}
