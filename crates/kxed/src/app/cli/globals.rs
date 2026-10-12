use clap::parser::ValueSource;
use clap::{Arg, ArgAction, ArgMatches};
use kxed_core::command::{
    COLOR_OPTION, ENV_OPTION, FORCE_OPTION, JSON_OPTION, VERBOSE_OPTION, VERBOSE_SHORT,
};
use std::ffi::OsString;

/// clap id 加前缀，与命令字段名（参数 id）不会撞名。
const JSON: &str = "kxed.json";
const COLOR: &str = "kxed.color";
const ENV: &str = "kxed.env";
const VERBOSE: &str = "kxed.verbose";
pub(super) const FORCE: &str = "kxed.force";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ColorMode {
    #[default]
    Auto,
    Always,
    Never,
}

impl ColorMode {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "always" => Some(Self::Always),
            "never" => Some(Self::Never),
            _ => None,
        }
    }
}

/// 全局选项的取值。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Globals {
    pub(super) json: bool,
    pub(super) color: ColorMode,
    pub(super) env: Option<String>,
    pub(super) verbose: u8,
}

/// clap 解析前的预扫描：clap 自己的帮助与报错要按 `--json`、`--color` 输出，冲突与未注册 plugin 的判定要知道命令词。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Scanned {
    pub(super) json: bool,
    pub(super) color: ColorMode,
    /// 不以 `-` 开头的参数，全局选项的取值已跳过；命令自己的选项值可能混在命令词之后。
    pub(super) words: Vec<String>,
}

impl Scanned {
    /// 遇到 `--` 停止；`--color` 的下一个参数不是合法取值时不消费它，留给 clap 报错。
    pub(super) fn scan(argv: &[OsString]) -> Self {
        let mut scanned = Self::default();
        let mut args = argv
            .iter()
            .skip(1)
            .filter_map(|arg| arg.to_str())
            .peekable();
        while let Some(arg) = args.next() {
            match arg {
                "--" => break,
                "--json" => scanned.json = true,
                "--color" => {
                    if let Some(mode) = args.peek().and_then(|next| ColorMode::parse(next)) {
                        scanned.color = mode;
                        args.next();
                    }
                }
                "--env" => {
                    args.next();
                }
                _ if arg.starts_with('-') => {
                    if let Some(mode) = arg.strip_prefix("--color=").and_then(ColorMode::parse) {
                        scanned.color = mode;
                    }
                }
                word => scanned.words.push(word.to_owned()),
            }
        }
        scanned
    }

    /// 命令词以 `path` 开头。
    pub(super) fn names(&self, path: &[&str]) -> bool {
        self.words.len() >= path.len()
            && self
                .words
                .iter()
                .zip(path)
                .all(|(word, segment)| word == segment)
    }
}

impl Globals {
    pub(super) fn from_matches(matches: &ArgMatches) -> Self {
        let color = matches
            .get_one::<String>(COLOR)
            .and_then(|mode| ColorMode::parse(mode))
            .unwrap_or_default();
        Self {
            json: matches.get_flag(JSON),
            color,
            env: matches.get_one::<String>(ENV).cloned(),
            verbose: matches.get_count(VERBOSE),
        }
    }
}

/// `serve` 不产出结果文档，`--json` 与 `--color` 在它上面没有对象：给了就按用法错误拒绝，不静默忽略。
/// `--env` 与 `-v` 对 `serve` 照常生效。
pub(super) fn refused_by_serve(matches: &ArgMatches) -> Option<&'static str> {
    if matches.get_flag(JSON) {
        return Some(JSON_OPTION);
    }
    (matches.value_source(COLOR) == Some(ValueSource::CommandLine)).then_some(COLOR_OPTION)
}

/// 长名与短名取自 kxed-core 的保留名常量：derive 拒绝的名字与这里注册的名字是同一份。
pub(super) fn args() -> [Arg; 4] {
    [
        Arg::new(JSON)
            .long(JSON_OPTION)
            .global(true)
            .action(ArgAction::SetTrue)
            .help("Write the result as one JSON document to stdout; errors on stderr are JSON too"),
        Arg::new(COLOR)
            .long(COLOR_OPTION)
            .global(true)
            .value_name("WHEN")
            .value_parser(["auto", "always", "never"])
            .default_value("auto")
            .help("Colors: auto colors terminals only and honors NO_COLOR and CLICOLOR_FORCE"),
        Arg::new(ENV)
            .long(ENV_OPTION)
            .global(true)
            .value_name("NAME")
            .help("Configuration environment, same as KXED_ENV"),
        Arg::new(VERBOSE)
            .short(VERBOSE_SHORT)
            .long(VERBOSE_OPTION)
            .global(true)
            .action(ArgAction::Count)
            .help("Log level: -v is info, -vv is debug; overrides RUST_LOG"),
    ]
}

pub(super) fn force() -> Arg {
    Arg::new(FORCE)
        .long(FORCE_OPTION)
        .action(ArgAction::SetTrue)
        .help("Run without asking for confirmation; required when there is no terminal")
}
