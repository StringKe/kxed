use crate::App;
use crate::assembly::{DefaultAssembly, configured_process_topology};
use crate::plugin::{PluginId, ProcessLocalProbe};
use crate::server::RuntimeConfigParts;

impl App {
    /// 与 start 同一判定：注册实例报 [`Plugin::check_config`]、只声明的类型报 [`Plugin::check_type_config`]，再报进程内实现面与依赖图。
    /// 集群与否取 Fabric 启动配置，多进程与否取 `server.multi_process || server.role != ProcessRole::All`，与启动期同源；还有只声明的类型时它们提供的 capability 看不见，缺依赖与缺 capability 留给 start。
    pub(super) fn plugin_errors(
        &self,
        parts: RuntimeConfigParts,
        registered: Vec<PluginId>,
    ) -> Vec<String> {
        let topology = configured_process_topology(
            parts.fabric.starts_clustered(),
            parts.server.is_multi_process(),
        );
        kxed_runtime::fabric::allowed_process_local(&parts.repository)
            .unwrap_or_default()
            .into_iter()
            .for_each(|surface| topology.allow_process_local(surface));
        let task =
            DefaultAssembly::task_plugin(parts.task, parts.task_storage, self.task_store.clone());
        let procedure = self.procedure_plugin();
        let framework =
            DefaultAssembly::preflight_framework_plugins(task, parts.resident, procedure);
        let probe = ProcessLocalProbe::new(parts.repository, registered)
            .with_capabilities(self.plugins.provided_capabilities_with(&framework))
            .with_http_body_limit(kxed_core::HttpBodyLimit::new(
                parts.server.limits.http_max_body_bytes,
            ))
            .with_http_handler_timeout(kxed_core::HttpHandlerTimeout::new(
                parts.server.limits.http_timeouts.handler,
            ))
            .with_published(self.plugins.published_with(&framework));
        let instances = self.plugins.ids();
        let declared_only = self
            .declared_plugins
            .iter()
            .filter(|declared| !instances.contains(&declared.id))
            .map(|declared| (declared.check)(&probe));
        let partial = self
            .declared_plugins
            .iter()
            .any(|declared| !instances.contains(&declared.id));
        let config = framework
            .check_config(&probe)
            .into_iter()
            .chain(self.plugins.check_config(&probe))
            .chain(declared_only)
            .filter_map(|checked| checked.err().map(|error| error.to_string()));
        let process_local = framework
            .process_local_surfaces(&probe)
            .into_iter()
            .chain(self.plugins.process_local_surfaces(&probe))
            .filter_map(|surfaces| {
                surfaces
                    .and_then(|uses| topology.check_process_local(&uses))
                    .err()
                    .map(|error| error.to_string())
            });
        let mut errors: Vec<String> = config.chain(process_local).collect();
        errors.extend(self.plugins.graph_errors(&framework, partial));
        errors.extend(self.deferred_duplicates(&framework));
        errors
    }
}
