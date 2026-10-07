use crate::assembly::DefaultAssembly;
use crate::plugin::{Plugin, PluginId, ProcessLocalProbe};
use crate::{App, RuntimeConfigParts};
use kxed_core::ProcessTopology;

impl App {
    /// 与 start 同一判定：每个将注册的 plugin 先报 [`Plugin::check_config`] 的配置错误，再报自己选用的进程内实现面，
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
        let probe = ProcessLocalProbe::new(parts.repository, registered);
        let task =
            DefaultAssembly::task_plugin(parts.task, parts.task_storage, self.task_store.clone());
        let config = std::iter::once(Plugin::check_config(&task, &probe))
            .chain(self.plugins.check_config(&probe))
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
