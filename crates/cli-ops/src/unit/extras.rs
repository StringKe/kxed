//! systemd 单元扩展选项：为多机/蓝绿槽位（`%i`）与后台 worker 模板补充额外 `Unit`/`Service` 字段，
//! 不改变 [`ServiceUnit::render`](super::ServiceUnit::render) 的既有默认输出。

/// 可选扩展字段：支持多 `EnvironmentFile`、`LoadCredentialEncrypted`、`ConditionPathExists`、`%i` 模板与日志/限额覆写。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServiceUnitExtras<'a> {
    pub(super) extra_wants: Vec<&'a str>,
    pub(super) extra_after: Vec<&'a str>,
    pub(super) condition_path_exists: Vec<&'a str>,
    pub(super) start_limit_interval_sec: Option<&'a str>,
    pub(super) extra_environment_files: Vec<&'a str>,
    pub(super) environments: Vec<(&'a str, &'a str)>,
    pub(super) encrypted_credentials: Vec<(&'a str, &'a str)>,
    pub(super) exec_start_override: Option<&'a str>,
    pub(super) watchdog_sec: Option<Option<&'a str>>,
    pub(super) restart_policy: Option<&'a str>,
    pub(super) timeout_stop_sec: Option<&'a str>,
    pub(super) limit_nofile: Option<&'a str>,
    pub(super) limit_core: Option<&'a str>,
    pub(super) standard_output: Option<&'a str>,
    pub(super) standard_error: Option<&'a str>,
    pub(super) syslog_identifier: Option<&'a str>,
}

impl<'a> ServiceUnitExtras<'a> {
    /// 创建空白扩展配置（所有字段保持 `ServiceUnit::render` 缺省值）。
    pub fn new() -> Self {
        Self::default()
    }

    /// 在 `[Unit]` 的 `Wants=` 追加依赖单元（如 `redis@app.service`）。
    pub fn wants(&mut self, unit: &'a str) -> &mut Self {
        self.extra_wants.push(unit);
        self
    }

    /// 在 `[Unit]` 的 `After=` 追加启动顺序依赖单元（如 `redis@app.service`）。
    pub fn after(&mut self, unit: &'a str) -> &mut Self {
        self.extra_after.push(unit);
        self
    }

    /// 追加 `[Unit]` `ConditionPathExists=`（支持 `%i` 模板路径）。
    pub fn condition_path_exists(&mut self, path: &'a str) -> &mut Self {
        self.condition_path_exists.push(path);
        self
    }

    /// 设置 `[Unit]` `StartLimitIntervalSec=`（如 `"0"`）。
    pub fn start_limit_interval_sec(&mut self, value: &'a str) -> &mut Self {
        self.start_limit_interval_sec = Some(value);
        self
    }

    /// 追加额外的 `EnvironmentFile=`（支持 `-` 前缀可选文件与 `%i` 槽位路径）。
    pub fn extra_environment_file(&mut self, path: &'a str) -> &mut Self {
        self.extra_environment_files.push(path);
        self
    }

    /// 追加 `Environment=KEY=VALUE`。
    pub fn environment(&mut self, key: &'a str, value: &'a str) -> &mut Self {
        self.environments.push((key, value));
        self
    }

    /// 追加 `LoadCredentialEncrypted=<name>:<path>`。
    pub fn load_credential_encrypted(&mut self, name: &'a str, path: &'a str) -> &mut Self {
        self.encrypted_credentials.push((name, path));
        self
    }

    /// 覆写默认 `ExecStart=`（例如直接运行 `/srv/<app>/slots/%i/current/<app> serve`）。
    pub fn exec_start_override(&mut self, command: &'a str) -> &mut Self {
        self.exec_start_override = Some(command);
        self
    }

    /// 覆写 `WatchdogSec=`；传 `None` 省略该行。
    pub fn watchdog_sec(&mut self, value: Option<&'a str>) -> &mut Self {
        self.watchdog_sec = Some(value);
        self
    }

    /// 覆写 `Restart=` 策略（默认 `"on-failure"`，例如改为 `"always"`）。
    pub fn restart_policy(&mut self, policy: &'a str) -> &mut Self {
        self.restart_policy = Some(policy);
        self
    }

    /// 覆写 `TimeoutStopSec=`（默认 `"30s"`）。
    pub fn timeout_stop_sec(&mut self, value: &'a str) -> &mut Self {
        self.timeout_stop_sec = Some(value);
        self
    }

    /// 覆写非 user 模式下的 `LimitNOFILE=`（默认 `"65536"`）。
    pub fn limit_nofile(&mut self, value: &'a str) -> &mut Self {
        self.limit_nofile = Some(value);
        self
    }

    /// 设置 `LimitCORE=`（如 `"infinity"`）。
    pub fn limit_core(&mut self, value: &'a str) -> &mut Self {
        self.limit_core = Some(value);
        self
    }

    /// 设置 `StandardOutput=`（如 `"append:/var/log/gw/app.log"`）。
    pub fn standard_output(&mut self, target: &'a str) -> &mut Self {
        self.standard_output = Some(target);
        self
    }

    /// 设置 `StandardError=`（如 `"append:/var/log/gw/app.log"`）。
    pub fn standard_error(&mut self, target: &'a str) -> &mut Self {
        self.standard_error = Some(target);
        self
    }

    /// 设置 `SyslogIdentifier=`（支持 `%i`，如 `"gw-hub-slot-%i"`）。
    pub fn syslog_identifier(&mut self, identifier: &'a str) -> &mut Self {
        self.syslog_identifier = Some(identifier);
        self
    }
}
