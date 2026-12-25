use super::args::clap_arg;
use super::builtin::{BUILTINS, Builtin};
use super::globals;
use crate::plugin::PluginId;
use clap::{ArgMatches, Command};
use kxed_core::command::{
    ArgSpec, CommandGroup, CommandRegistration, CommandTier, ENV_FILE_OPTION, command_groups,
    command_registrations,
};
use std::collections::BTreeMap;

const SERVE: &str = "serve";
const ROOT_ABOUT: &str =
    "Start the server with no command or with serve; run one operations command and exit otherwise";
const SERVE_ABOUT: &str = "Start the server, same as running without a command";
/// 内建命令在冲突报错里的来源。
const BUILTIN_SOURCE: &str = "kxed";

kxed_core::command_group!(
    "ai",
    "Describe application contracts or generate AI coding guidelines"
);
kxed_core::command_group!("config", "Check and show the configuration that serve uses");
kxed_core::command_group!(
    "credentials",
    "Show or replace the encrypted credentials file"
);
kxed_core::command_group!(
    "probe",
    "Probe readiness or liveness of a running process without curl"
);
kxed_core::command_group!(
    "service",
    "Register this binary as a systemd service and control it"
);

/// 命令树里的一条命令：要拿到 `App` 的内建命令，或 inventory 里的 `CommandRegistration`。
#[derive(Clone, Copy)]
pub(super) enum Entry {
    Builtin(&'static Builtin),
    Registration(&'static CommandRegistration),
}

impl Entry {
    pub(super) fn path(self) -> &'static [&'static str] {
        match self {
            Self::Builtin(builtin) => builtin.path,
            Self::Registration(registration) => registration.path,
        }
    }

    pub(super) fn name(self) -> String {
        self.path().join(" ")
    }

    pub(super) fn args(self) -> &'static [ArgSpec] {
        match self {
            Self::Builtin(builtin) => builtin.args,
            Self::Registration(registration) => registration.args,
        }
    }

    pub(super) fn tier(self) -> CommandTier {
        match self {
            Self::Builtin(builtin) => builtin.tier,
            Self::Registration(registration) => registration.tier,
        }
    }

    pub(super) fn destructive(self) -> bool {
        matches!(self, Self::Registration(registration) if registration.destructive)
    }

    fn source(self) -> &'static str {
        match self {
            Self::Builtin(_) => BUILTIN_SOURCE,
            Self::Registration(registration) => registration.source,
        }
    }

    fn command(self, segment: &'static str) -> Command {
        let (about, long_about) = match self {
            Self::Builtin(builtin) => (builtin.about, ""),
            Self::Registration(registration) => (registration.about, registration.long_about),
        };
        let optional_values = match self {
            Self::Builtin(builtin) => builtin.optional_values,
            Self::Registration(_) => &[],
        };
        let args = self.args().iter().map(|spec| {
            let arg = clap_arg(spec);
            if optional_values.contains(&spec.name) {
                arg.num_args(0..=1).default_missing_value("")
            } else {
                arg
            }
        });
        let mut command = Command::new(segment).about(about).args(args);
        if !long_about.is_empty() {
            command = command.long_about(long_about);
        }
        if self.destructive() {
            command = command.arg(globals::force());
        }
        let has_own_env_file = self
            .args()
            .iter()
            .any(|spec| spec.name == ENV_FILE_OPTION || spec.long == Some(ENV_FILE_OPTION));
        if !has_own_env_file {
            command = command.arg(globals::env_file());
        }
        command
    }
}

/// 本 App 可见的命令树。冲突的声明不进树，冲突本身记在 `conflicts`，分发时以 70 结束、预检列为错误。
pub(super) struct Tree {
    entries: Vec<Entry>,
    conflicts: Vec<String>,
}

pub(super) enum Resolved<'m> {
    Serve(&'m ArgMatches),
    Run(Entry, &'m ArgMatches),
}

#[derive(Default)]
struct Node {
    children: BTreeMap<&'static str, Node>,
    entry: Option<Entry>,
}

impl Tree {
    pub(super) fn collect(readers: &[PluginId]) -> Self {
        let mut all: Vec<Entry> = BUILTINS.iter().map(Entry::Builtin).collect();
        all.extend(
            command_registrations()
                .into_iter()
                .filter(|registration| registration.is_visible_to(readers))
                .map(Entry::Registration),
        );
        all.sort_by(|left, right| left.path().cmp(right.path()));
        let mut entries: Vec<Entry> = Vec::with_capacity(all.len());
        let mut conflicts = Vec::new();
        for entry in all {
            match entries.iter().find(|kept| kept.path() == entry.path()) {
                Some(kept) => conflicts.push(format!(
                    "command \"{}\" is declared by {} and {}",
                    entry.name(),
                    kept.source(),
                    entry.source()
                )),
                None => entries.push(entry),
            }
        }
        let mut leaves = Vec::with_capacity(entries.len());
        for entry in &entries {
            let path = entry.path();
            let child = entries
                .iter()
                .find(|other| other.path().len() > path.len() && other.path().starts_with(path));
            match child {
                Some(child) => conflicts.push(format!(
                    "command \"{}\" is declared by {} but {} declares \"{}\"; a command cannot also be a group",
                    entry.name(),
                    entry.source(),
                    child.source(),
                    child.name()
                )),
                None => leaves.push(*entry),
            }
        }
        Self {
            entries: leaves,
            conflicts,
        }
    }

    pub(super) fn conflicts(&self) -> &[String] {
        &self.conflicts
    }

    /// `word` 是本 App 某条命令路径的首段。
    pub(super) fn has_root(&self, word: &str) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.path().first().is_some_and(|root| *root == word))
    }

    pub(super) fn command(&self, name: String, version: String) -> Command {
        let mut root = Node::default();
        for entry in &self.entries {
            root.insert(entry.path(), *entry);
        }
        let command = Command::new(name.clone())
            .bin_name(name)
            .version(version)
            .about(ROOT_ABOUT)
            .args(globals::args())
            .arg(globals::env_file())
            .subcommand(
                Command::new(SERVE)
                    .about(SERVE_ABOUT)
                    .arg(globals::env_file()),
            );
        let groups = command_groups();
        root.children
            .into_iter()
            .fold(command, |command, (segment, child)| {
                command.subcommand(child.build(&mut vec![segment], &groups))
            })
    }

    /// 没有子命令或子命令是 `serve` 时启动服务；返回的 `ArgMatches` 是最深一层，全局选项已传播到这里。
    pub(super) fn resolve<'m>(&self, matches: &'m ArgMatches) -> Resolved<'m> {
        let mut path: Vec<&str> = Vec::new();
        let mut current = matches;
        while let Some((name, sub)) = current.subcommand() {
            path.push(name);
            current = sub;
        }
        if path.is_empty() || path == [SERVE] {
            return Resolved::Serve(current);
        }
        match self
            .entries
            .iter()
            .find(|entry| entry.path() == path.as_slice())
        {
            Some(entry) => Resolved::Run(*entry, current),
            None => unreachable!("clap matched a command path that is not in the tree: {path:?}"),
        }
    }
}

impl Node {
    fn insert(&mut self, path: &'static [&'static str], entry: Entry) {
        match path.split_first() {
            None => self.entry = Some(entry),
            Some((segment, rest)) => self
                .children
                .entry(*segment)
                .or_default()
                .insert(rest, entry),
        }
    }

    fn build(self, path: &mut Vec<&'static str>, groups: &[&'static CommandGroup]) -> Command {
        let segment = *path.last().expect("a command path has a segment");
        if let Some(entry) = self.entry {
            return entry.command(segment);
        }
        let joined = path.join(" ");
        let mut group = Command::new(segment)
            .subcommand_required(true)
            .arg_required_else_help(true);
        if let Some(declared) = groups.iter().find(|declared| declared.path == joined) {
            group = group.about(declared.about);
        }
        for (child_segment, child) in self.children {
            path.push(child_segment);
            group = group.subcommand(child.build(path, groups));
            path.pop();
        }
        group
    }
}

/// 编进 binary 却因 owner plugin 没注册而不出现的命令：clap 只会报未知子命令，这里给出原因。
/// `words` 是命令行上的命令词，与声明的路径一方是另一方的前缀即算指向它。
pub(super) fn unregistered(words: &[String], readers: &[PluginId]) -> Option<String> {
    let registration = command_registrations().into_iter().find(|registration| {
        !registration.is_visible_to(readers)
            && !words.is_empty()
            && registration
                .path
                .iter()
                .zip(words)
                .all(|(segment, word)| segment == word)
    })?;
    let shared = registration.path.len().min(words.len());
    let owners: Vec<&str> = registration
        .owners
        .iter()
        .map(|owner| super::builtin::short_type_name(owner().name()))
        .collect();
    Some(format!(
        "\"{}\" belongs to {}, which this app does not register",
        registration.path[..shared].join(" "),
        owners.join(" or ")
    ))
}

/// 注册了 `SeaOrmPlugin` 的 binary 没编入迁移命令时，`migrate` 只是一个未知子命令：点出要开的 feature。
pub(super) fn missing_feature(words: &[String], readers: &[PluginId]) -> Option<String> {
    let built = cfg!(feature = "seaorm-migration");
    migrate_note(words.first()?, registers_seaorm(readers), built)
}

pub(super) fn migrate_note(word: &str, registered: bool, built: bool) -> Option<String> {
    (word == "migrate" && registered && !built).then(|| {
        "\"migrate\" needs the kxed feature seaorm-migration: this app registers SeaOrmPlugin, but the binary was built without the migration commands".to_owned()
    })
}

#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
fn registers_seaorm(readers: &[PluginId]) -> bool {
    readers.contains(&PluginId::of::<kxed_plugins::seaorm::SeaOrmPlugin>())
}

#[cfg(not(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
)))]
fn registers_seaorm(_: &[PluginId]) -> bool {
    false
}

/// 预检与分发用同一份判定：本 App 可见命令里的重名与「叶子又是组」。
pub(crate) fn command_conflicts(readers: &[PluginId]) -> Vec<String> {
    Tree::collect(readers).conflicts
}
