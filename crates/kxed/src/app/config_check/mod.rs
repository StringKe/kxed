use super::App;
use crate::assembly::{DefaultAssembly, TransportPlugin};
use crate::{ConfigLoader, ConfigRepository, RuntimeConfig};
use std::fmt;

mod identities;
mod plugin_checks;
mod process_local;
#[cfg(test)]
mod tests;

use identities::declared_identities;
pub use identities::{DeclaredIdentity, IdentityKind};

/// 设为 `1`、`true` 或 `yes`（不分大小写）时 `run`、`run_blocking` 与 `supervise` 只检查配置：打印 [`ConfigReport`] 后退出，
/// 全部通过退出码 0，否则 78（`EX_CONFIG`），不绑定端口也不连接外部服务。空值、`0`、`false`、`no` 正常启动，其他取值按预检失败退出 78。
pub const CONFIG_CHECK_VARIABLE: &str = "KXED_CONFIG_CHECK";
const EX_CONFIG: i32 = 78;

/// 本进程是否以 [`CONFIG_CHECK_VARIABLE`] 运行，不认识的取值也算。连库与迁移优先放进 [`App::plugins_with`]，预检不执行它；
/// 必须在 `run` 之前连外部服务的代码据此跳过，让预检仍然不碰外部服务。
pub fn config_check_requested() -> bool {
    check_request() != CheckRequest::Off
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CheckRequest {
    Off,
    On,
    Unrecognized,
}

fn check_request() -> CheckRequest {
    std::env::var(CONFIG_CHECK_VARIABLE).map_or(CheckRequest::Off, |value| parse_request(&value))
}

/// 构建期写的 `RUN KXED_CONFIG_CHECK=on` 若按未设处理，进程会正式启动并停在监听上，构建挂住而不是失败。
fn parse_request(value: &str) -> CheckRequest {
    let value = value.trim();
    let is = |words: [&str; 3]| words.iter().any(|word| value.eq_ignore_ascii_case(word));
    if value.is_empty() || is(["0", "false", "no"]) {
        CheckRequest::Off
    } else if is(["1", "true", "yes"]) {
        CheckRequest::On
    } else {
        CheckRequest::Unrecognized
    }
}

fn unrecognized_value() -> String {
    format!("{CONFIG_CHECK_VARIABLE} must be 1, true or yes to run the config check, or empty, 0, false or no to start normally")
}

/// [`App::check_config`] 的结果：错误一次列全，不在第一个失败处停下。
#[derive(Clone, Debug, Default)]
pub struct ConfigReport {
    pub environment: String,
    pub files: Vec<String>,
    pub errors: Vec<String>,
    /// 没有 schema 认领的 namespace，含未用 `config_section!` 登记的 section 与 owner plugin 没注册的 section；
    /// `config.strict` 为 true 时它们合成一条 `errors`，与 `start` 的失败相同。
    pub unclaimed: Vec<String>,
    /// 集群内必须一致的键与其取值指纹，跨进程对比指纹即可发现漂移而不暴露取值。
    pub cluster_consistent: Vec<(String, String)>,
    /// 跨进程与落库记录按 identity 找 handler；派生 identity 随 crate 名和类型名变化，
    /// 上线前对比新旧 binary 的这一段即可发现改名，按 (kind, owner, identity) 排序。
    pub identities: Vec<DeclaredIdentity>,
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
        for namespace in &self.unclaimed {
            writeln!(formatter, "unclaimed: {namespace}")?;
        }
        for (path, fingerprint) in &self.cluster_consistent {
            writeln!(formatter, "cluster_consistent: {path} {fingerprint}")?;
        }
        for declared in &self.identities {
            writeln!(formatter, "identity: {declared}")?;
        }
        Ok(())
    }
}

impl App {
    /// 加载并校验配置：framework section 与本 App 注册或按类型声明（`plugins_with`、`declare_plugin`）的 plugin 认领的 section，以及与 `start` 同一判定的
    /// App 登记与 setter 覆盖值、App 直接登记的路由与监听、静态挂载目录、进程内 TLS 证书与私钥、公网暴露、Livecell 转发、Resident 托管、plugin 配置、plugin 依赖图、进程内数据面和未认领 namespace。
    /// 不启动 plugin，也不执行 `plugins_with` 的闭包：plugin 在 `start` 里加入的路由，和只声明的 plugin 依赖实例的判定与进程内实现面，都留到 `start` 判定。
    pub fn check_config(&self) -> ConfigReport {
        let mut report = ConfigReport {
            identities: declared_identities(),
            ..ConfigReport::default()
        };
        let runtime = match &self.runtime_config {
            Some(config) => config.clone(),
            None => {
                let loaded = ConfigLoader::new().load().map_err(Into::into).and_then(
                    |repository| -> crate::Result<RuntimeConfig> {
                        report.describe(&repository);
                        RuntimeConfig::from_repository(repository)
                    },
                );
                match loaded {
                    Ok(config) => config,
                    Err(error) => {
                        report.errors.push(error.to_string());
                        return report;
                    }
                }
            }
        };
        let repository = runtime.repository();
        if self.runtime_config.is_some() {
            report.describe(repository);
        }
        let (tcp, udp) = runtime.listener_binds();
        let listeners = [
            self.tcp.check_configured("tcp", tcp),
            self.udp.check_configured("udp", udp),
        ];
        report
            .errors
            .extend(listeners.into_iter().filter_map(Result::err));
        if let Err(error) = kxed_fabric::allowed_process_local(repository) {
            report.errors.push(error.to_string());
        }
        let mut registered = DefaultAssembly::registered_ids(&self.plugins);
        registered.extend(self.declared_plugins.iter().map(|declared| declared.id));
        // `config` section 的错误由 claim_sections 列出，此时按默认的 strict 判定。
        let strict = super::config_report::strict(repository).unwrap_or(true);
        report.errors.extend(super::config_report::claim_sections(
            repository,
            &registered,
        ));
        report.unclaimed = repository.unclaimed_namespaces();
        if let Err(error) = super::config_report::check_unclaimed(repository, &registered, strict) {
            report.errors.push(error.to_string());
        }
        let mut parts = runtime.clone().into_parts();
        // `start` 在第一条登记错误处停下，预检把 App 与路由表攒下的登记错误全部列出。
        let registrations = self
            .startup_errors
            .iter()
            .chain(&self.router.startup_errors);
        report.push_unique(registrations.cloned());
        let assembly = [
            DefaultAssembly::validate_declarations(self),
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
        if let Err(error) = kxed_resident::check_hosting(&parts.resident, parts.fabric.capabilities)
        {
            report.errors.push(error.to_string());
        }
        report.push_unique(self.plugin_errors(parts, registered));
        for check in kxed_core::section_checks() {
            for key in check.cluster_consistent {
                let path = format!("{}.{key}", check.namespace);
                let pointer = format!("/{}", key.replace('.', "/"));
                let effective = match repository.get::<serde_json::Value>(&path) {
                    Ok(value) => value,
                    Err(_) => (check.defaults)()
                        .pointer(&pointer)
                        .cloned()
                        .unwrap_or_default(),
                };
                report
                    .cluster_consistent
                    .push((path, fingerprint(&effective)));
            }
        }
        report
    }

    /// `KXED_CONFIG_CHECK=1` 时打印报告并以 0 或 78 结束进程。
    pub(super) fn exit_if_config_check(&self) {
        let request = check_request();
        if request == CheckRequest::Off {
            return;
        }
        let mut report = self.check_config();
        if request == CheckRequest::Unrecognized {
            report.errors.insert(0, unrecognized_value());
        }
        print!("{report}");
        std::process::exit(if report.is_ok() { 0 } else { EX_CONFIG });
    }

    /// 包住 `run()` 之前读配置的结果：预检模式下出错时打印 FAIL 报告并以 78 退出，与 `run()` 内的预检一致，其余情况原样返回。
    /// 报告只含这一条错误，`run()` 内的其余检查不再执行。
    pub fn exit_on_config_error<T, E: fmt::Display>(result: Result<T, E>) -> Result<T, E> {
        match result {
            Err(error) if config_check_requested() => {
                let mut report = ConfigReport::failed(&error);
                if check_request() == CheckRequest::Unrecognized {
                    report.errors.insert(0, unrecognized_value());
                }
                print!("{report}");
                std::process::exit(EX_CONFIG);
            }
            other => other,
        }
    }
}

impl ConfigReport {
    pub(super) fn failed(error: &dyn fmt::Display) -> Self {
        Self {
            errors: vec![error.to_string()],
            ..Self::default()
        }
    }

    /// 同一条错误可能由多个判定各报一次（登记错误与 `start` 的首条判定、plugin 的预检与启动判定），报告只列一次。
    fn push_unique(&mut self, errors: impl IntoIterator<Item = String>) {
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

/// 环境变量里的标量总是文本，文件里可能是数字或布尔；按文本取指纹，同一取值在不同来源下指纹相同。
fn fingerprint(value: &serde_json::Value) -> String {
    let text = match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    blake3::hash(text.as_bytes()).to_hex()[..16].to_owned()
}
