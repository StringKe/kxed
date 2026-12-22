use crate::assembly::{configured_process_topology, DefaultAssembly};
use crate::plugin::{Plugin, PluginId, ProcessLocalProbe};
use crate::server::RuntimeConfigParts;
use crate::App;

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
        let probe = ProcessLocalProbe::new(parts.repository, registered)
            .with_http_body_limit(kxed_core::HttpBodyLimit::new(
                parts.server.limits.http_max_body_bytes,
            ))
            .with_http_handler_timeout(kxed_core::HttpHandlerTimeout::new(
                parts.server.limits.http_timeouts.handler,
            ))
            .with_published(self.plugins.published());
        let task =
            DefaultAssembly::task_plugin(parts.task, parts.task_storage, self.task_store.clone());
        let procedure = self.procedure_plugin();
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
        let config = [
            Plugin::check_config(&task, &probe),
            Plugin::check_config(&procedure, &probe),
        ]
        .into_iter()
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
        let mut errors: Vec<String> = config.chain(process_local).collect();
        let framework = DefaultAssembly::capability_plugins(task, parts.resident);
        errors.extend(self.plugins.graph_errors(&framework, partial));
        errors.extend(self.deferred_duplicates());
        errors
    }
}
