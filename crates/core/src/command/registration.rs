use super::{
    ArgError, ArgSpec, CommandCheck, CommandFuture, CommandTarget, ParsedArgs, ParsedCommand,
};
use crate::plugin::PluginId;
use crate::AppCtx;
use std::any::Any;

/// 命令的执行档位。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CommandTier {
    /// 只读编进 binary 的声明与配置：不启动 plugin、不绑端口、不连外部服务。
    Offline,
    /// 按命令进程改写配置后启动全部 plugin，再执行命令体，最后停机。
    Boot,
}

/// 一条命令的静态登记，由 `#[derive(Command)]` 经 inventory 提交。`owners` 为空的命令总是出现；
/// 否则至少一个 owner 被本 App 注册、声明或内嵌时才出现，与 config section 的读者是同一口径。
pub struct CommandRegistration {
    /// 完整路径，例如 `["task", "dead", "list"]`。
    pub path: &'static [&'static str],
    /// 类型 rustdoc 的第一段。
    pub about: &'static str,
    /// 类型 rustdoc 第一段之后的部分，没有时为空串。
    pub long_about: &'static str,
    pub args: &'static [ArgSpec],
    pub tier: CommandTier,
    /// 破坏性命令：facade 追加 `--force`，TTY 下交互确认，非 TTY 缺 `--force` 时以 64 退出。
    pub destructive: bool,
    pub owners: &'static [fn() -> PluginId],
    /// `module_path!()::Type`，只用于冲突诊断。
    pub source: &'static str,
    pub parse: fn(&ParsedArgs) -> Result<ParsedCommand, ArgError>,
    /// [`Command::check`](super::Command::check)：facade 在 `run` 之前、破坏性命令的确认提示之前调用。
    pub check: for<'a> fn(&'a (dyn Any + Send + Sync), &'a AppCtx) -> CommandCheck<'a>,
    /// [`Command::target`](super::Command::target)：破坏性命令在 `check` 之后、确认提示之前调用，结果写进提示。
    pub target: for<'a> fn(&'a mut (dyn Any + Send + Sync), &'a AppCtx) -> CommandTarget<'a>,
    pub run: fn(ParsedCommand, AppCtx) -> CommandFuture,
}

inventory::collect!(CommandRegistration);

impl CommandRegistration {
    /// 路径用空格连接，例如 `task dead list`。
    pub fn name(&self) -> String {
        self.path.join(" ")
    }

    /// `readers` 是本 App 注册、声明与内嵌的 plugin，与预检判定 section 读者用同一份。
    pub fn is_visible_to(&self, readers: &[PluginId]) -> bool {
        self.owners.is_empty() || self.owners.iter().any(|owner| readers.contains(&owner()))
    }
}

/// 全部登记的命令，按路径排序；重名与「叶子又是组」由 facade 建树时判定，这里不去重。
pub fn command_registrations() -> Vec<&'static CommandRegistration> {
    let mut registrations: Vec<&'static CommandRegistration> =
        inventory::iter::<CommandRegistration>.into_iter().collect();
    registrations.sort_by(|left, right| {
        left.path
            .cmp(right.path)
            .then(left.source.cmp(right.source))
    });
    registrations
}

/// 命令组在 `--help` 里的一行说明，由 [`command_group!`](crate::command_group) 登记；组下没有可见命令时整组不出现。
pub struct CommandGroup {
    /// 空格分隔的组路径，例如 `task dead`。
    pub path: &'static str,
    pub about: &'static str,
}

inventory::collect!(CommandGroup);

/// 全部登记的组说明，按路径排序；同一路径登记多次时取 `about` 排序后的首个，结果与链接顺序无关。
pub fn command_groups() -> Vec<&'static CommandGroup> {
    let mut groups: Vec<&'static CommandGroup> =
        inventory::iter::<CommandGroup>.into_iter().collect();
    groups.sort_by_key(|group| (group.path, group.about));
    groups.dedup_by_key(|group| group.path);
    groups
}

/// 给一个命令组写 `--help` 里的说明；应用、capability 与 plugin 都用它，命令本身仍由 `#[derive(Command)]` 声明。
/// ```
/// kxed_core::command_group!("orders", "Inspect and replay orders");
/// let groups = kxed_core::command::command_groups();
/// assert!(groups.iter().any(|group| group.path == "orders"));
/// ```
#[macro_export]
macro_rules! command_group {
    ($path:literal, $about:literal $(,)?) => {
        $crate::__inventory::submit! {
            $crate::command::CommandGroup { path: $path, about: $about }
        }
    };
}

/// 按用户名或 `--id` 指定一条记录的命令共用的参数组：位置参数 `username: Option<String>` 与 `--id <ID>` 的 `id: Option<I>` 二选一，`I` 缺省 `i64`。
/// 参数依次是可省略的 `id: <类型>,`、`--id` 的说明、可省略的位置参数说明（缺省 `Login username`）与 `#[command]` 属性加 `struct Name;` 或 `struct Name { .. }`；
/// 花括号里是排在用户名之前的必填位置参数，写法同普通 struct 字段，不能叫 `username` 或 `id`。可选的用户名之后不能再跟必填位置参数，其余参数写成 `--` 选项。
/// ```ignore
/// kxed::username_or_id_command! {
///     id: uuid::Uuid,
///     "Customer id from orders customer list",
///     "Customer login name",
///     #[command(name = "orders customer update", destructive)]
///     struct AssignCustomer {
///         #[arg(help = "Queue name")]
///         queue: String,
///     }
/// }
/// ```
#[macro_export]
macro_rules! username_or_id_command {
    (@declare $id:ty, $id_help:literal, $username_help:literal, $(#[$meta:meta])* struct $name:ident;) => {
        $crate::username_or_id_command!(@declare $id, $id_help, $username_help, $(#[$meta])* struct $name {});
    };
    (@declare $id:ty, $id_help:literal, $username_help:literal, $(#[$meta:meta])* struct $name:ident { $($leading:tt)* }) => {
        #[derive($crate::command::Command)]
        $(#[$meta])*
        struct $name {
            $($leading)*
            #[arg(required_unless = "id", help = $username_help)]
            username: Option<String>,
            #[arg(long, value_name = "ID", conflicts_with = "username", help = $id_help)]
            id: Option<$id>,
        }
    };
    (id: $id:ty, $id_help:literal, $username_help:literal, $($rest:tt)*) => {
        $crate::username_or_id_command!(@declare $id, $id_help, $username_help, $($rest)*);
    };
    (id: $id:ty, $id_help:literal, $($rest:tt)*) => {
        $crate::username_or_id_command!(@declare $id, $id_help, "Login username", $($rest)*);
    };
    ($id_help:literal, $username_help:literal, $($rest:tt)*) => {
        $crate::username_or_id_command!(@declare i64, $id_help, $username_help, $($rest)*);
    };
    ($id_help:literal, $($rest:tt)*) => {
        $crate::username_or_id_command!(@declare i64, $id_help, "Login username", $($rest)*);
    };
}

/// derive 生成 [`CommandRegistration::owners`] 时用它，宏展开不必命名 `PluginId` 所在路径。
#[doc(hidden)]
pub fn owner_of<P: 'static>() -> PluginId {
    PluginId::of::<P>()
}

pub const JSON_OPTION: &str = "json";
pub const COLOR_OPTION: &str = "color";
pub const ENV_OPTION: &str = "env";
pub const CONFIG_DIR_OPTION: &str = "config-dir";
pub const ENV_FILE_OPTION: &str = "env-file";
pub const VERBOSE_OPTION: &str = "verbose";
pub const VERBOSE_SHORT: char = 'v';
/// facade 的全局选项长名，命令参数的长名不能重名；保留名规则只在这里定义，facade 建 clap 参数时引用这些常量。
pub const GLOBAL_OPTIONS: [&str; 8] = [
    JSON_OPTION,
    COLOR_OPTION,
    ENV_OPTION,
    CONFIG_DIR_OPTION,
    ENV_FILE_OPTION,
    VERBOSE_OPTION,
    "help",
    "version",
];
/// 全局选项占用的短名：`-v`、`-h`、`-V`。
pub const RESERVED_SHORTS: [char; 3] = [VERBOSE_SHORT, 'h', 'V'];
/// 命令路径首段不能用的名字。
pub const RESERVED_ROOTS: [&str; 2] = ["serve", "help"];
/// facade 给破坏性命令追加的选项，这类命令自己不能声明同名长名。
pub const FORCE_OPTION: &str = "force";

/// 路径段与参数长名的写法：小写 kebab-case，以字母开头。
pub const fn is_path_segment(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_lowercase() || bytes[bytes.len() - 1] == b'-' {
        return false;
    }
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        let allowed = byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
        let doubled = byte == b'-' && index + 1 < bytes.len() && bytes[index + 1] == b'-';
        if !allowed || doubled {
            return false;
        }
        index += 1;
    }
    true
}

const fn same(left: &str, right: &str) -> bool {
    let (left, right) = (left.as_bytes(), right.as_bytes());
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

const fn listed(names: &[&str], name: &str) -> bool {
    let mut index = 0;
    while index < names.len() {
        if same(names[index], name) {
            return true;
        }
        index += 1;
    }
    false
}

/// `#[derive(Command)]` 在展开里对每条声明做的编译期断言。derive 为了把错误标在字段上自带一份前置检查，kxed-macros 不能依赖本 crate；那份检查比这里松时，声明在这里编译失败，两处因此不会各走各的。
#[doc(hidden)]
pub const fn assert_names(path: &[&str], longs: &[&str], shorts: &[char], destructive: bool) {
    assert!(!path.is_empty(), "the command path is empty");
    assert!(
        !listed(&RESERVED_ROOTS, path[0]),
        "the command path starts with a reserved word"
    );
    let mut index = 0;
    while index < path.len() {
        assert!(
            is_path_segment(path[index]),
            "a command path segment is not lowercase kebab-case"
        );
        index += 1;
    }
    index = 0;
    while index < longs.len() {
        let long = longs[index];
        assert!(
            is_path_segment(long),
            "an option name is not lowercase kebab-case"
        );
        assert!(
            !listed(&GLOBAL_OPTIONS, long),
            "an option uses the name of a global option"
        );
        assert!(
            !(destructive && same(long, FORCE_OPTION)),
            "a destructive command declares --force itself"
        );
        index += 1;
    }
    index = 0;
    while index < shorts.len() {
        let short = shorts[index];
        let mut reserved = 0;
        while reserved < RESERVED_SHORTS.len() {
            assert!(
                short != RESERVED_SHORTS[reserved],
                "an option uses a reserved short name"
            );
            reserved += 1;
        }
        index += 1;
    }
}
