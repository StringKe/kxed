use std::fmt;

/// 声明跨进程名字的入口：`#[task]`、`#[dispatch]`、`#[event]`、`#[on(E, durable)]` 订阅者、`#[resident]` 与 `#[handles]` 的 `name`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NameKind {
    Dispatch,
    Durable,
    Event,
    Message,
    Resident,
    Task,
}

impl fmt::Display for NameKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Dispatch => "dispatch",
            Self::Durable => "durable",
            Self::Event => "event",
            Self::Message => "message",
            Self::Resident => "resident",
            Self::Task => "task",
        })
    }
}

/// 一条编译进 binary 的名字声明；`explicit` 为 false 表示名字由类型名或函数名派生。
/// `owner` 只用于 `Message`：消息所属 Resident 的名字，消息键在这个名字内派生。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct DeclaredName {
    pub kind: NameKind,
    pub name: &'static str,
    pub explicit: bool,
    pub aliases: &'static [&'static str],
    pub owner: Option<&'static str>,
}

impl fmt::Display for DeclaredName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} ", self.kind)?;
        if let Some(owner) = self.owner {
            write!(formatter, "{owner}/")?;
        }
        formatter.write_str(self.name)?;
        // 登记里没有消息名是否显式写出的事实，消息行不标来源。
        if self.kind != NameKind::Message {
            let origin = if self.explicit { "explicit" } else { "derived" };
            write!(formatter, " {origin}")?;
        }
        if !self.aliases.is_empty() {
            write!(formatter, " aliases={}", self.aliases.join(","))?;
        }
        Ok(())
    }
}

pub(super) fn declared_names() -> Vec<DeclaredName> {
    let tasks = inventory::iter::<kxed_runtime::task::TaskRegistration>
        .into_iter()
        .map(|task| DeclaredName {
            kind: NameKind::Task,
            name: task.name,
            explicit: task.explicit,
            aliases: task.aliases,
            owner: None,
        });
    let dispatches = inventory::iter::<crate::mailbox::DispatchRegistration>
        .into_iter()
        .map(|dispatch| DeclaredName {
            kind: NameKind::Dispatch,
            name: dispatch.name,
            explicit: dispatch.explicit,
            aliases: &[],
            owner: None,
        });
    let events = inventory::iter::<kxed_runtime::event::EventCodecRegistration>
        .into_iter()
        .map(|event| DeclaredName {
            kind: NameKind::Event,
            name: event.name,
            explicit: event.explicit,
            aliases: &[],
            owner: None,
        });
    let mut names: Vec<_> = tasks
        .chain(dispatches)
        .chain(durable_subscribers())
        .chain(events)
        .chain(residents())
        .chain(messages())
        .collect();
    names.sort_unstable_by_key(|declared| (declared.kind, declared.owner, declared.name));
    names
}

/// 投递记录按这个名字找回订阅者；没有 `name = ".."` 时名字随函数名变化。
fn durable_subscribers() -> impl Iterator<Item = DeclaredName> {
    inventory::iter::<kxed_runtime::event::EventOn>
        .into_iter()
        .filter(|on| on.delivery == kxed_runtime::event::OnDelivery::Durable)
        .map(|on| {
            let named = kxed_runtime::event::durable_name(on.handler);
            DeclaredName {
                kind: NameKind::Durable,
                name: on.handler,
                explicit: named.is_some_and(|named| named.explicit),
                aliases: named.map(|named| named.aliases).unwrap_or_default(),
                owner: None,
            }
        })
}

/// 缺省名字取类型名最后一段：与它不同就是 `name = ".."` 显式写出的。
fn residents() -> impl Iterator<Item = DeclaredName> {
    inventory::iter::<kxed_runtime::resident::ResidentRegistration>
        .into_iter()
        .map(|resident| DeclaredName {
            kind: NameKind::Resident,
            name: resident.name,
            explicit: name_is_explicit(resident.name, resident.type_path),
            aliases: &[],
            owner: None,
        })
}

fn name_is_explicit(name: &str, type_path: &str) -> bool {
    let type_name = type_path.rsplit("::").next().unwrap_or(type_path);
    name != type_name
}

fn messages() -> impl Iterator<Item = DeclaredName> {
    inventory::iter::<kxed_runtime::resident::MessageHandlerRegistration>
        .into_iter()
        .map(|message| DeclaredName {
            kind: NameKind::Message,
            name: message.message,
            explicit: false,
            aliases: &[],
            owner: Some(message.resident_name),
        })
}

#[cfg(test)]
mod tests {
    use super::{name_is_explicit, DeclaredName, NameKind};

    fn row(kind: NameKind, name: &'static str, owner: Option<&'static str>) -> String {
        DeclaredName {
            kind,
            name,
            explicit: false,
            aliases: &[],
            owner,
        }
        .to_string()
    }

    #[test]
    fn resident_and_message_rows_name_what_a_rename_would_change() {
        assert_eq!(
            row(NameKind::Resident, "Room", None),
            "resident Room derived"
        );
        assert_eq!(
            row(NameKind::Message, "Join", Some("Room")),
            "message Room/Join"
        );
        assert_eq!(row(NameKind::Task, "Report", None), "task Report derived");
        assert_eq!(
            row(NameKind::Durable, "on_paid", None),
            "durable on_paid derived"
        );
    }

    #[crate::event]
    struct ListedPaid {
        n: u64,
    }

    #[crate::on(ListedPaid, durable, name = "listed.on_paid", aliases = ["listed::old::on_paid"])]
    async fn listed_on_paid(_event: ListedPaid) -> Result<(), crate::AppErr> {
        Ok(())
    }

    #[crate::on(ListedPaid, durable)]
    async fn listed_audit(_event: ListedPaid) -> Result<(), crate::AppErr> {
        Ok(())
    }

    /// 输出 durable 订阅者的持久名字与别名列表，供发布前核对声明标识。
    #[test]
    fn durable_subscribers_are_listed_with_their_persistent_name() {
        let rows: Vec<String> = super::declared_names()
            .into_iter()
            .filter(|declared| declared.kind == NameKind::Durable)
            .map(|declared| declared.to_string())
            .collect();
        assert!(
            rows.contains(
                &"durable listed.on_paid explicit aliases=listed::old::on_paid".to_owned()
            ),
            "{rows:?}"
        );
        let derived = "durable listed_audit derived";
        assert!(rows.contains(&derived.to_owned()), "{rows:?}");
        let _ = ListedPaid { n: 0 }.n;
    }

    #[test]
    fn a_name_other_than_the_type_name_is_explicit() {
        assert!(!name_is_explicit("Room", "app::chat::Room"));
        assert!(name_is_explicit("Room", "app::chat::ChatRoom"));
        assert!(name_is_explicit("chat.room", "app::chat::Room"));
    }
}
