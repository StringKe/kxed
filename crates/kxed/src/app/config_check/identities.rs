use std::fmt;

/// 声明 identity 的入口：`#[task]`、`#[dispatch]`、`#[event]`、`#[resident]` 的 namespace 与 `#[handles]` 的消息名。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IdentityKind {
    Dispatch,
    Event,
    Message,
    Resident,
    Task,
}

impl fmt::Display for IdentityKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Dispatch => "dispatch",
            Self::Event => "event",
            Self::Message => "message",
            Self::Resident => "resident",
            Self::Task => "task",
        })
    }
}

/// 一条编译进 binary 的 identity 声明；`explicit` 为 false 表示 identity 由类型名派生。
/// `owner` 只用于 `Message`：消息所属 Resident 的 namespace，消息键在这个 namespace 内派生。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredIdentity {
    pub kind: IdentityKind,
    pub identity: &'static str,
    pub version: u32,
    pub explicit: bool,
    pub aliases: &'static [&'static str],
    pub owner: Option<&'static str>,
}

impl fmt::Display for DeclaredIdentity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} ", self.kind)?;
        if let Some(owner) = self.owner {
            write!(formatter, "{owner}/")?;
        }
        write!(formatter, "{} v{}", self.identity, self.version)?;
        // 登记里没有消息名是否显式写出的事实，消息行不标来源。
        if self.kind != IdentityKind::Message {
            let origin = if self.explicit { "explicit" } else { "derived" };
            write!(formatter, " {origin}")?;
        }
        if !self.aliases.is_empty() {
            write!(formatter, " aliases={}", self.aliases.join(","))?;
        }
        Ok(())
    }
}

pub(super) fn declared_identities() -> Vec<DeclaredIdentity> {
    let tasks = inventory::iter::<kxed_task::TaskDeclaration>
        .into_iter()
        .map(|task| DeclaredIdentity {
            kind: IdentityKind::Task,
            identity: task.identity,
            version: task.version,
            explicit: task.explicit,
            aliases: task.aliases,
            owner: None,
        });
    let dispatches = inventory::iter::<crate::mailbox::DispatchReg>
        .into_iter()
        .map(|dispatch| DeclaredIdentity {
            kind: IdentityKind::Dispatch,
            identity: dispatch.name,
            version: dispatch.version,
            explicit: dispatch.explicit,
            aliases: &[],
            owner: None,
        });
    let events = inventory::iter::<kxed_event::EventCodecReg>
        .into_iter()
        .map(|event| DeclaredIdentity {
            kind: IdentityKind::Event,
            identity: event.identity,
            version: event.version,
            explicit: event.explicit,
            aliases: &[],
            owner: None,
        });
    let mut identities: Vec<_> = tasks
        .chain(dispatches)
        .chain(events)
        .chain(residents())
        .chain(messages())
        .collect();
    identities.sort_unstable_by_key(|declared| (declared.kind, declared.owner, declared.identity));
    identities
}

/// 缺省 namespace 取类型名最后一段：与它不同就是 `namespace = ".."` 显式写出的。
fn residents() -> impl Iterator<Item = DeclaredIdentity> {
    inventory::iter::<kxed_resident::ResidentDecl>
        .into_iter()
        .map(|resident| DeclaredIdentity {
            kind: IdentityKind::Resident,
            identity: resident.namespace,
            version: resident.version,
            explicit: namespace_is_explicit(resident.namespace, resident.type_path),
            aliases: &[],
            owner: None,
        })
}

fn namespace_is_explicit(namespace: &str, type_path: &str) -> bool {
    let type_name = type_path.rsplit("::").next().unwrap_or(type_path);
    namespace != type_name
}

fn messages() -> impl Iterator<Item = DeclaredIdentity> {
    inventory::iter::<kxed_resident::MessageHandlerReg>
        .into_iter()
        .map(|message| {
            let version = inventory::iter::<kxed_resident::ResidentDecl>
                .into_iter()
                .find(|resident| resident.namespace == message.namespace)
                .map_or(0, |resident| resident.version);
            DeclaredIdentity {
                kind: IdentityKind::Message,
                identity: message.message,
                version,
                explicit: false,
                aliases: &[],
                owner: Some(message.namespace),
            }
        })
}

#[cfg(test)]
mod tests {
    use super::{namespace_is_explicit, DeclaredIdentity, IdentityKind};

    fn row(kind: IdentityKind, identity: &'static str, owner: Option<&'static str>) -> String {
        DeclaredIdentity {
            kind,
            identity,
            version: 2,
            explicit: false,
            aliases: &[],
            owner,
        }
        .to_string()
    }

    #[test]
    fn resident_and_message_rows_name_what_a_rename_would_change() {
        assert_eq!(
            row(IdentityKind::Resident, "Room", None),
            "resident Room v2 derived"
        );
        assert_eq!(
            row(IdentityKind::Message, "Join", Some("Room")),
            "message Room/Join v2"
        );
        assert_eq!(
            row(IdentityKind::Task, "app::Report", None),
            "task app::Report v2 derived"
        );
    }

    #[test]
    fn a_namespace_other_than_the_type_name_is_explicit() {
        assert!(!namespace_is_explicit("Room", "app::chat::Room"));
        assert!(namespace_is_explicit("Room", "app::chat::ChatRoom"));
        assert!(namespace_is_explicit("chat.room", "app::chat::Room"));
    }
}
