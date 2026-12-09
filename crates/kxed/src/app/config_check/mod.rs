use super::App;
use crate::assembly::{DefaultAssembly, TransportPlugin};
use crate::plugin::PluginId;
use crate::server::RuntimeConfig;
use kxed_core::ConfigRepository;
use serde::ser::{SerializeMap, SerializeStruct};
use serde::{Serialize, Serializer};
use std::fmt;

mod names;
mod plugin_checks;
mod process_local;
mod suggest;
#[cfg(test)]
mod tests;

use names::declared_names;
pub use names::{DeclaredName, NameKind};

/// [`App::check_config`] 的结果：错误一次列全，不在第一个失败处停下。`./app config check` 打印它，PASS 退出 0，FAIL 退出 78；
/// `--json` 时序列化为 `{status, environment, files, errors, hints, unclaimed, cluster_consistent: [{key, fingerprint}], names}`。
#[derive(Clone, Debug, Default)]
pub struct ConfigReport {
    pub environment: String,
    pub files: Vec<String>,
    pub errors: Vec<String>,
    /// 不影响 PASS 的提示：当前配置能启动，但某个权衡可能不符合预期。
    pub hints: Vec<String>,
    /// 编入 binary 的 section 都不认领的 namespace，通常是拼错的键；`config.strict` 为 true 时它们合成一条 `errors`，与 `start` 的失败相同。
    pub unclaimed: Vec<String>,
    /// 集群内必须一致的键与其取值指纹，跨进程对比指纹即可发现漂移而不暴露取值。
    pub cluster_consistent: Vec<(String, String)>,
    /// 跨进程与落库记录按名字找 handler；缺省名字随类型名或函数名变化，上线前对比前后构建的 binary 这一段即可发现改名，按 (kind, owner, name) 排序。
    pub names: Vec<DeclaredName>,
}

impl ConfigReport {
    pub fn is_ok(&self) -> bool {
        self.errors.is_empty()
    }
}

impl fmt::Display for ConfigReport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let status = if self.is_ok() { "PASS" } else { "FAIL" };
        writeln!(formatter, "config check: {status}")?;
        if !self.environment.is_empty() {
            writeln!(formatter, "environment: {}", self.environment)?;
        }
        for file in &self.files {
            writeln!(formatter, "file: {file}")?;
        }
        for error in &self.errors {
            writeln!(formatter, "error: {error}")?;
        }
        for hint in &self.hints {
            writeln!(formatter, "hint: {hint}")?;
        }
        for namespace in &self.unclaimed {
            writeln!(formatter, "unclaimed: {namespace}")?;
        }
        for (path, fingerprint) in &self.cluster_consistent {
            writeln!(formatter, "cluster_consistent: {path} {fingerprint}")?;
        }
        for declared in &self.names {
            writeln!(formatter, "name: {declared}")?;
        }
        Ok(())
    }
}

impl Serialize for ConfigReport {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut report = serializer.serialize_struct("ConfigReport", 8)?;
        report.serialize_field("status", if self.is_ok() { "PASS" } else { "FAIL" })?;
        report.serialize_field("environment", &self.environment)?;
        report.serialize_field("files", &self.files)?;
        report.serialize_field("errors", &self.errors)?;
        report.serialize_field("hints", &self.hints)?;
        report.serialize_field("unclaimed", &self.unclaimed)?;
        report.serialize_field(
            "cluster_consistent",
            &Fingerprints(&self.cluster_consistent),
        )?;
        report.serialize_field("names", &self.names)?;
        report.end()
    }
}

struct Fingerprints<'a>(&'a [(String, String)]);

impl Serialize for Fingerprints<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            self.0
                .iter()
                .map(|(key, fingerprint)| Fingerprint { key, fingerprint }),
        )
    }
}

struct Fingerprint<'a> {
    key: &'a str,
    fingerprint: &'a str,
}

impl Serialize for Fingerprint<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut entry = serializer.serialize_map(Some(2))?;
        entry.serialize_entry("key", self.key)?;
        entry.serialize_entry("fingerprint", self.fingerprint)?;
        entry.end()
    }
}

/// `call_timeout` 小于接管跨度时，一次调用可能落在冷接管的握手里；它是提示而不是失败。
fn resident_call_timeout_hint(
    settings: &kxed_runtime::resident::ResidentSettings,
) -> Option<String> {
    let span = kxed_runtime::resident::claim_span(settings);
    (settings.call_timeout < span).then(|| {
        format!(
            "residents.call_timeout ({:?}) is below the leave-hold window ({:?}): a cold takeover may not finish within one call",
            settings.call_timeout, span
        )
    })
}

/// 启用进程内 TLS 但尚未就绪混合后量子密钥交换时给出非阻断提示。
fn tls_pqc_readiness_hint(tls: &crate::server::TlsSettings) -> Option<String> {
    let mut reasons = Vec::new();
    if cfg!(all(feature = "tls-ring", not(feature = "tls"))) {
        reasons.push(
            "binary is built with feature `tls-ring` (switch to feature `tls` for X25519MLKEM768)",
        );
    }
    if tls.key_exchange_policy == crate::server::TlsKeyExchangePolicy::Classic {
        reasons.push("server.tls.key_exchange_policy is \"classic\"");
    }
    if !tls.tls13_only() {
        reasons.push("server.tls.min_version allows TLS 1.2");
    }
    (!reasons.is_empty()).then(|| {
        format!(
            "server.tls is not fully post-quantum ready ({}); consider feature `tls`, server.tls.min_version = \"1.3\", and key_exchange_policy = \"hybrid_preferred\" or \"hybrid_only\"",
            reasons.join("; ")
        )
    })
}

/// 只依赖加载结果，校验失败时也给出，多机对比指纹时 FAIL 的进程同样可比。
/// 取指纹要读各键，读过的 section 会被算作应用自用，所以要在全部判定之后调用。
fn cluster_fingerprints(repository: &ConfigRepository) -> Vec<(String, String)> {
    kxed_runtime::fabric::cluster_consistent_fingerprints(repository)
}

impl App {
    /// 加载并校验配置：framework 与应用自己的 section、本 App 注册或按类型声明（`plugins_with`、`declare_plugin`）的 plugin 的 section、`provide_with` 与 `config_rule` 的闭包、`uses_config` 声明的 section，以及与 `start` 同一判定的 App 登记与 setter 覆盖值、`provide` 与框架 state 的类型重复、App 直接登记的路由与监听、静态挂载目录、进程内 TLS 证书与私钥、公网暴露、Livecell 转发、Resident 托管、plugin 配置、plugin 依赖图、进程内数据面、未认领 namespace、读取它的 plugin 没注册的 section、命令树的重名与「叶子又是组」，以及 `run` 与 `supervise` 安装日志时读取的 `KXED_LOG_FORMAT` 与 `RUST_LOG`。
    /// 不启动 plugin，也不执行 `plugins_with` 的闭包：plugin 在 `start` 里加入的路由，和只声明的 plugin 依赖实例的判定与进程内实现面，以及 plugin 在 start 里提供的 state 与 `provide` 的类型重复，都留到 `start` 判定。
    pub fn check_config(&self) -> ConfigReport {
        let mut report = ConfigReport {
            names: declared_names(),
            ..ConfigReport::default()
        };
        let readers = self.command_readers();
        report.push_unique(super::cli::command_conflicts(&readers));
        let repository = match self.loader().load() {
            Ok(repository) => repository,
            Err(error) => {
                report.errors.push(error.to_string());
                return report;
            }
        };
        report.describe(&repository);
        let runtime = match RuntimeConfig::from_repository(repository.clone()) {
            Ok(config) => config,
            Err(error) => {
                report.errors.push(error.to_string());
                report.cluster_consistent = cluster_fingerprints(&repository);
                return report;
            }
        };
        let repository = runtime.repository();
        let (tcp, udp) = runtime.listener_binds();
        let listeners = [
            self.tcp.check_configured("tcp", tcp),
            self.udp.check_configured("udp", udp),
        ];
        report
            .errors
            .extend(listeners.into_iter().filter_map(Result::err));
        if let Err(error) = kxed_runtime::fabric::allowed_process_local(repository) {
            report.errors.push(error.to_string());
        }
        // embedded 只让 section 有读者；probe 与其余判定按 start 实际注册的条目，不含 embedded。
        let mut registered = DefaultAssembly::registered_ids(self.plugins.ids());
        registered.extend(self.declared_plugins.iter().map(|declared| declared.id));
        // `config` section 的错误由 claim_sections 列出，此时按默认的 strict 判定。
        let strict = super::config_report::strict(repository).unwrap_or(true);
        report
            .errors
            .extend(super::config_report::claim_sections(repository, &readers));
        self.router.claim_host_config_keys(repository);
        report.unclaimed = repository.unclaimed_namespaces();
        report
            .hints
            .extend(suggest::unclaimed_hints(&report.unclaimed));
        if let Err(error) = super::config_report::check_unclaimed(repository, strict) {
            report.errors.push(error.to_string());
        }
        report.push_unique(self.configured_errors(repository));
        self.warn_unregistered_webhooks(repository);
        let unregistered =
            super::config_report::check_unregistered_owners(repository, &readers, strict);
        if let Err(error) = unregistered {
            report.errors.push(error.to_string());
        }
        report.push_unique(self.duplicate_states());
        let mut parts = runtime.clone().into_parts();
        // `start` 在第一条登记错误处停下，预检把 App 与路由表攒下的登记错误全部列出。
        let registrations = self
            .startup_errors
            .iter()
            .chain(&self.router.startup_errors);
        report.push_unique(registrations.cloned());
        let assembly = [
            DefaultAssembly::validate_declarations(self),
            crate::assembly::peer_discovery::check_configured(
                parts.fabric.discovery_mode,
                &parts.task_storage,
                self.task_store.is_some(),
            ),
            crate::assembly::DefaultAssembly::check_durable_event_configured(
                &parts.task_storage,
                self.task_store.is_some(),
            ),
            TransportPlugin::check_configured_registrations(self, &parts),
            TransportPlugin::check_configured_listeners(self, &parts),
            TransportPlugin::check_configured_serve_files(self, &parts),
            TransportPlugin::check_configured_exposure(self, &parts, &registered),
        ];
        report.push_unique(
            assembly
                .into_iter()
                .filter_map(Result::err)
                .map(|error| error.to_string()),
        );
        if let Err(error) = self.apply_overrides(&mut parts.task, &mut parts.server.limits) {
            report.errors.push(error.to_string());
        }
        report.errors.extend(plugin_checks::errors(
            repository,
            &registered,
            parts.fabric.capabilities,
        ));
        if let Err(error) =
            kxed_runtime::resident::check_hosting(&parts.resident, parts.fabric.capabilities)
        {
            report.errors.push(error.to_string());
        }
        if let Some(hint) = resident_call_timeout_hint(&parts.resident) {
            report.hints.push(hint);
        }
        if let Some(tls) = parts.server.serve.tls.as_ref() {
            if let Some(hint) = tls_pqc_readiness_hint(tls) {
                report.hints.push(hint);
            }
        }
        let http_tls = parts
            .server
            .serve
            .tls
            .as_ref()
            .is_some_and(|tls| tls.listeners.http);
        if let Some(hint) = crate::assembly::transport::startup_log::plaintext_secure_cookie_hint(
            repository,
            &registered,
            http_tls,
        ) {
            report.hints.push(hint);
        }
        if let Some(hint) = plugin_checks::mesh_trusted_proxy_hint(repository, &registered) {
            report.hints.push(hint);
        }
        report.push_unique(self.plugin_errors(parts, registered));
        report.push_unique(self.logging_error());
        report.cluster_consistent = cluster_fingerprints(repository);
        report
    }

    /// 本 App 注册、按类型声明与内嵌的 plugin：section 有读者、owner 是它们的命令出现，用的是同一份。
    pub(crate) fn command_readers(&self) -> Vec<PluginId> {
        let mut readers = DefaultAssembly::registered_ids(self.plugins.config_reader_ids());
        readers.extend(
            self.declared_plugins
                .iter()
                .flat_map(super::builder::DeclaredPlugin::config_reader_ids),
        );
        readers
    }
}

impl ConfigReport {
    /// 同一条错误可能由多个判定各报一次（登记错误与 `start` 的首条判定、plugin 的预检与启动判定），报告只列一次。
    pub(crate) fn push_unique(&mut self, errors: impl IntoIterator<Item = String>) {
        for error in errors {
            if !self.errors.contains(&error) {
                self.errors.push(error);
            }
        }
    }

    fn describe(&mut self, repository: &ConfigRepository) {
        let sources = repository.sources();
        self.environment = sources.environment.clone();
        self.files = sources
            .files
            .iter()
            .map(|file| file.display().to_string())
            .collect();
    }
}
