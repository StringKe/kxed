use super::App;
use crate::assembly::{DefaultAssembly, TransportPlugin};
use crate::{ConfigLoader, ConfigRepository, RuntimeConfig};
use std::fmt;

mod plugin_checks;
mod process_local;

/// 设为 `1` 时 `run`、`run_blocking` 与 `supervise` 只检查配置：打印 [`ConfigReport`] 后退出，
/// 全部通过退出码 0，否则 78（`EX_CONFIG`），不绑定端口也不连接外部服务。
pub const CONFIG_CHECK_VARIABLE: &str = "KXED_CONFIG_CHECK";
const EX_CONFIG: i32 = 78;

/// 本进程是否以 [`CONFIG_CHECK_VARIABLE`] 运行。连库与迁移优先放进 [`App::plugins_with`]，预检不执行它；
/// 必须在 `run` 之前连外部服务的代码据此跳过，让预检仍然不碰外部服务。
pub fn config_check_requested() -> bool {
    std::env::var(CONFIG_CHECK_VARIABLE).as_deref() == Ok("1")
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
    /// 上线前对比新旧 binary 的这一段即可发现改名，按 (kind, identity) 排序。
    pub identities: Vec<DeclaredIdentity>,
}

/// 声明 identity 的入口：`#[task]`、`#[dispatch]` 与 `#[event]`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IdentityKind {
    Dispatch,
    Event,
    Task,
}

impl fmt::Display for IdentityKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Dispatch => "dispatch",
            Self::Event => "event",
            Self::Task => "task",
        })
    }
}

/// 一条编译进 binary 的 identity 声明；`explicit` 为 false 表示 identity 由 `<crate>::类型名` 派生。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredIdentity {
    pub kind: IdentityKind,
    pub identity: &'static str,
    pub version: u32,
    pub explicit: bool,
    pub aliases: &'static [&'static str],
}

impl fmt::Display for DeclaredIdentity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let origin = if self.explicit { "explicit" } else { "derived" };
        write!(
            formatter,
            "{} {} v{} {origin}",
            self.kind, self.identity, self.version
        )?;
        if !self.aliases.is_empty() {
            write!(formatter, " aliases={}", self.aliases.join(","))?;
        }
        Ok(())
    }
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
    /// App 登记与 setter 覆盖值、App 直接登记的路由与监听、静态挂载目录、进程内 TLS 证书与私钥、公网暴露、Livecell 转发、plugin 配置、plugin 依赖图、进程内数据面和未认领 namespace。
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
        let assembly = [
            DefaultAssembly::validate(self),
            TransportPlugin::check_configured_registrations(self, &parts),
            TransportPlugin::check_configured_serve_files(self, &parts),
            TransportPlugin::check_configured_exposure(self, &parts, &registered),
        ];
        report.errors.extend(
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
        for error in self.plugin_errors(parts, registered) {
            if !report.errors.contains(&error) {
                report.errors.push(error);
            }
        }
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
        if !config_check_requested() {
            return;
        }
        let report = self.check_config();
        print!("{report}");
        std::process::exit(if report.is_ok() { 0 } else { EX_CONFIG });
    }

    /// 包住 `run()` 之前读配置的结果：预检模式下出错时打印 FAIL 报告并以 78 退出，与 `run()` 内的预检一致，其余情况原样返回。
    /// 报告只含这一条错误，`run()` 内的其余检查不再执行。
    pub fn exit_on_config_error<T, E: fmt::Display>(result: Result<T, E>) -> Result<T, E> {
        match result {
            Err(error) if config_check_requested() => {
                print!("{}", ConfigReport::failed(&error));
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

fn declared_identities() -> Vec<DeclaredIdentity> {
    let tasks = inventory::iter::<kxed_task::TaskDeclaration>
        .into_iter()
        .map(|task| DeclaredIdentity {
            kind: IdentityKind::Task,
            identity: task.identity,
            version: task.version,
            explicit: task.explicit,
            aliases: task.aliases,
        });
    let dispatches = inventory::iter::<crate::mailbox::DispatchReg>
        .into_iter()
        .map(|dispatch| DeclaredIdentity {
            kind: IdentityKind::Dispatch,
            identity: dispatch.name,
            version: dispatch.version,
            explicit: dispatch.explicit,
            aliases: &[],
        });
    let events = inventory::iter::<kxed_event::EventCodecReg>
        .into_iter()
        .map(|event| DeclaredIdentity {
            kind: IdentityKind::Event,
            identity: event.identity,
            version: event.version,
            explicit: event.explicit,
            aliases: &[],
        });
    let mut identities: Vec<_> = tasks.chain(dispatches).chain(events).collect();
    identities.sort_unstable_by_key(|declared| (declared.kind, declared.identity));
    identities
}

/// 环境变量里的标量总是文本，文件里可能是数字或布尔；按文本取指纹，同一取值在不同来源下指纹相同。
fn fingerprint(value: &serde_json::Value) -> String {
    let text = match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    blake3::hash(text.as_bytes()).to_hex()[..16].to_owned()
}
