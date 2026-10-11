use super::{ArgError, ArgSpec, CommandFuture, ParsedArgs};
use crate::plugin::PluginId;
use crate::AppCtx;
use std::any::Any;

/// 命令的执行档位。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandTier {
    /// 只读编进 binary 的声明与配置：不启动 plugin、不绑端口、不连外部服务。
    Offline,
    /// 按命令进程改写配置后启动全部 plugin，再执行命令体，最后停机。
    Boot,
}

/// 一条命令的静态登记，由 `#[derive(Command)]` 经 inventory 提交。`owners` 为空的命令总是出现；
/// 否则至少一个 owner 被本 App 注册、声明或内嵌时才出现，与 config section 的读者是同一口径。
pub struct CommandDecl {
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
    pub parse: fn(&ParsedArgs) -> Result<Box<dyn Any + Send>, ArgError>,
    pub run: fn(Box<dyn Any + Send>, AppCtx) -> CommandFuture,
}

inventory::collect!(CommandDecl);

impl CommandDecl {
    /// 路径用空格连接，例如 `task dead list`。
    pub fn name(&self) -> String {
        self.path.join(" ")
    }

    /// `readers` 是本 App 注册、声明与内嵌的 plugin，与预检判定 section 读者用同一份。
    pub fn visible(&self, readers: &[PluginId]) -> bool {
        self.owners.is_empty() || self.owners.iter().any(|owner| readers.contains(&owner()))
    }
}

/// 全部登记的命令，按路径排序；重名与「叶子又是组」由 facade 建树时判定，这里不去重。
pub fn command_decls() -> Vec<&'static CommandDecl> {
    let mut decls: Vec<&'static CommandDecl> = inventory::iter::<CommandDecl>.into_iter().collect();
    decls.sort_by(|left, right| {
        left.path
            .cmp(right.path)
            .then(left.source.cmp(right.source))
    });
    decls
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

/// derive 生成 [`CommandDecl::owners`] 时用它，宏展开不必命名 `PluginId` 所在路径。
#[doc(hidden)]
pub fn owner_of<P: 'static>() -> PluginId {
    PluginId::of::<P>()
}

/// facade 的全局选项长名，命令参数不能重名。
pub const GLOBAL_OPTIONS: [&str; 6] = ["json", "color", "env", "verbose", "help", "version"];
/// 全局选项占用的短名：`-v`、`-h`、`-V`。
pub const RESERVED_SHORTS: [char; 3] = ['v', 'h', 'V'];
/// 命令路径首段不能用的名字。
pub const RESERVED_ROOTS: [&str; 2] = ["serve", "help"];
/// facade 给破坏性命令追加的选项，这类命令自己不能声明同名参数。
pub const FORCE_OPTION: &str = "force";

/// 路径段与参数长名的写法：小写 kebab-case，以字母开头。
pub fn is_path_segment(segment: &str) -> bool {
    segment.starts_with(|first: char| first.is_ascii_lowercase())
        && !segment.ends_with('-')
        && !segment.contains("--")
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}
