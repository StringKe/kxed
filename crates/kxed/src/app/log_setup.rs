use super::App;
use crate::logging::{LogFormat, LogGuard, Logging, filtered_layers, install_layers, parse_filter};
use kxed_core::report::ErrorReporter;

const FILTER_VARIABLE: &str = "RUST_LOG";
const FORMAT_VARIABLE: &str = "KXED_LOG_FORMAT";
/// `-v` 与 `-vv` 的过滤器，`serve` 与命令进程共用。
const VERBOSE_FILTER: &str = "info";
const VERY_VERBOSE_FILTER: &str = "debug";
const COMMAND_FILTER: &str = "warn";

/// `run` 与 `supervise` 入口在启动前安装的进程日志；`start` 不安装，测试与嵌入场景自行决定。
pub(crate) enum LogSetup {
    /// 按 `RUST_LOG` 与 `KXED_LOG_FORMAT`；进程已有全局 subscriber 时沿用它。
    FromEnv,
    Custom(Box<Logging>),
    Disabled,
}

impl App {
    /// 替换入口安装的默认日志设置。已有全局 subscriber 时启动失败，而不是静默丢掉这份设置。
    pub fn logging(mut self, logging: Logging) -> Self {
        self.logging = LogSetup::Custom(Box::new(logging));
        self
    }

    /// 入口不安装 subscriber，由应用自己安装或不记录日志。
    pub fn without_logging(mut self) -> Self {
        self.logging = LogSetup::Disabled;
        self
    }

    /// 把 HTTP 5xx、Task 失败结算、Event 订阅者失败、被兜住的 panic 与业务经 `ctx.report(&error)` 上报的失败交给 `reporter`；
    /// 这是注册 reporter 的唯一入口，可多次调用，每个 reporter 都收到全部事件。
    pub fn report_errors(mut self, reporter: impl ErrorReporter) -> Self {
        self.reporting.reporter(reporter);
        self
    }

    /// 带这些 `AppErr` code 的事件不上报，例如业务上预期的 `conflict`。
    pub fn dont_report<I>(mut self, codes: I) -> Self
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        self.reporting.dont_report(codes);
        self
    }

    /// 按比例抽样上报，默认 `1.0` 全部上报；超出 `0..=1` 时 `start` 与 `config check` 同样失败。
    pub fn report_sample(mut self, rate: f64) -> Self {
        if let Err(error) = self.reporting.sample(rate) {
            self.startup_errors.push(error.to_string());
        }
        self
    }

    /// 启动时替换进程内的上报设置，上一个 App 的 reporter 不会收到本 App 的事件。
    pub(super) fn install_error_reporting(&self) -> crate::Result<()> {
        self.reporting.install()?;
        Ok(())
    }

    /// `serve -v` 为 info、`-vv` 为 debug，与命令进程同一含义，盖过 `RUST_LOG` 与 `App::logging` 给的过滤器。
    pub(super) fn install_logging(&mut self) -> crate::Result<Option<LogGuard>> {
        let logging = match std::mem::replace(&mut self.logging, LogSetup::Disabled) {
            LogSetup::Disabled => None,
            LogSetup::FromEnv if tracing::dispatcher::has_been_set() => None,
            LogSetup::FromEnv => Some(self.env_logging()?),
            LogSetup::Custom(logging) => Some(*logging),
        };
        let logging = logging.map(|logging| match self.log_verbosity {
            0 => logging,
            1 => logging.filter(VERBOSE_FILTER),
            _ => logging.filter(VERY_VERBOSE_FILTER),
        });
        Ok(logging.map(Logging::init).transpose()?)
    }

    /// 命令进程的 stdout 只放结果，日志写 stderr，`--json` 的输出因此能整体交给管道。
    /// 缺省 `warn`，设了 `RUST_LOG` 时以它为准，`-v` 为 info、`-vv` 为 debug；`App::logging` 给的过滤器与追加的 Layer 照常生效，`without_logging` 时不安装。命令进程短命，不导出 OTLP。
    pub(crate) fn install_command_logging(&mut self, verbose: u8) -> crate::Result<()> {
        let (custom, layers) = match std::mem::replace(&mut self.logging, LogSetup::Disabled) {
            LogSetup::Disabled => return Ok(()),
            LogSetup::Custom(logging) => {
                let (filter, layers) = logging.into_filter_and_layers();
                (Some(filter), layers)
            }
            LogSetup::FromEnv => (None, Vec::new()),
        };
        let directives = match (custom, verbose) {
            (_, 1) => VERBOSE_FILTER.to_owned(),
            (_, 2..) => VERY_VERBOSE_FILTER.to_owned(),
            (Some(filter), _) => filter,
            (None, _) if is_set(FILTER_VARIABLE) => {
                Logging::from_variables()?.into_filter_and_layers().0
            }
            (None, _) => COMMAND_FILTER.to_owned(),
        };
        parse_filter(&directives)?;
        if tracing::dispatcher::has_been_set() {
            return Ok(());
        }
        let format = match std::env::var(FORMAT_VARIABLE) {
            Ok(format) if !format.trim().is_empty() => format.parse()?,
            _ => LogFormat::Text,
        };
        #[cfg_attr(
            not(any(feature = "inspect", feature = "debug-bar")),
            allow(unused_mut)
        )]
        let mut layers = filtered_layers(&directives, format, std::io::stderr, layers)?;
        // 启动档命令同样启动 `InspectPlugin`，与服务进程装同一组层，它不会因找不到 Layer 而告警。
        #[cfg(feature = "inspect")]
        layers.push(Box::new(kxed_plugins::inspect::layer()));
        #[cfg(feature = "debug-bar")]
        layers.push(Box::new(kxed_plugins::debug_bar::layer()));
        install_layers(layers)?;
        Ok(())
    }

    /// 预检报出入口安装日志时才会遇到的解析错误；`telemetry` 段已由 section 校验覆盖，这里不重复报。
    pub(crate) fn logging_error(&self) -> Option<String> {
        let parsed = match &self.logging {
            LogSetup::FromEnv if !tracing::dispatcher::has_been_set() => {
                Logging::from_variables().map(drop)
            }
            LogSetup::Custom(logging) => logging.env_filter().map(drop),
            LogSetup::FromEnv | LogSetup::Disabled => Ok(()),
        };
        parsed.err().map(|error| error.to_string())
    }

    /// `telemetry` 与 App 读同一个 loader，`App::config` 换了配置目录时 OTLP 跟着换。
    fn env_logging(&self) -> crate::Result<Logging> {
        let logging = Logging::from_variables()?;
        #[cfg(feature = "otel")]
        let logging = logging.telemetry(&self.loader().load()?)?;
        Ok(logging)
    }
}

fn is_set(variable: &str) -> bool {
    std::env::var(variable).is_ok_and(|value| !value.trim().is_empty())
}

#[cfg(all(test, feature = "otel"))]
mod tests {
    use crate::App;
    use kxed_core::ConfigLoader;

    #[test]
    fn default_logging_reads_telemetry_through_the_loader_given_to_the_app() {
        let loader = ConfigLoader::testing()
            .with_override("telemetry.otlp.enabled", true)
            .unwrap()
            .with_override("telemetry.service_name", "orders")
            .unwrap();
        let logging = App::new().config(loader).env_logging().unwrap();
        assert!(format!("{logging:?}").contains("otlp: true"), "{logging:?}");
    }
}
