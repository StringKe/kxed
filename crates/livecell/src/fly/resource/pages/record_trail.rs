//! 详情页末尾的「创建与更新」：从记录的审计列取时间与操作人，资源不用各写一份。

use crate::fly::i18n::{msg, text};
use crate::fly::ops::AuditActorBatchResolver;
use crate::fly::panel::PanelDefaults;
use crate::sdui::{
    DateEntry, Infolist, PageLanguage, Schema, Section, Surface, TextEntry, cell_text,
};
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::sync::Arc;

const SYSTEM: &str = "system";

struct Moment {
    at: &'static str,
    by_id: &'static str,
    by_type: &'static str,
    by: &'static str,
    at_label: &'static str,
    by_label: &'static str,
}

const MOMENTS: [Moment; 3] = [
    Moment {
        at: "created_at",
        by_id: "created_by_id",
        by_type: "created_by_type",
        by: "created_by",
        at_label: "fly-record-trail-created-at",
        by_label: "fly-record-trail-created-by",
    },
    Moment {
        at: "updated_at",
        by_id: "updated_by_id",
        by_type: "updated_by_type",
        by: "updated_by",
        at_label: "fly-record-trail-updated-at",
        by_label: "fly-record-trail-updated-by",
    },
    Moment {
        at: "deleted_at",
        by_id: "deleted_by_id",
        by_type: "deleted_by_type",
        by: "deleted_by",
        at_label: "fly-record-trail-deleted-at",
        by_label: "fly-record-trail-deleted-by",
    },
];

/// 详情页显示创建与更新的人和时间，用 `PanelDefaults::record_trail` 打开。
#[derive(Clone)]
pub struct RecordTrail {
    resolver: AuditActorBatchResolver,
}

impl RecordTrail {
    /// `resolver` 把 `(actor_type, actor_id)` 批量换成姓名，与 `AuditLogPresenter::with_actor_resolver` 同一形状；没给出的写「未知账号」加编号。
    pub fn new<F, Fut>(resolver: F) -> Self
    where
        F: Fn(Vec<(String, String)>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = HashMap<(String, String), String>> + Send + 'static,
    {
        Self {
            resolver: Arc::new(move |pairs| Box::pin(resolver(pairs))),
        }
    }
}

impl std::fmt::Debug for RecordTrail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordTrail").finish_non_exhaustive()
    }
}

impl PartialEq for RecordTrail {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.resolver, &other.resolver)
    }
}

impl Eq for RecordTrail {}

/// 面板没打开、或记录没有 `updated_at` 时不出这一段：只有 `created_at` 的流水表，时间由资源自己按业务含义命名。
pub(super) async fn load(raw: Value, language: &impl PageLanguage) -> Option<Value> {
    let trail = PanelDefaults::current().current_record_trail()?.clone();
    let Value::Object(raw) = raw else {
        return None;
    };
    raw.get("updated_at")?;
    let pairs: BTreeSet<_> = MOMENTS
        .iter()
        .filter_map(|moment| actor(&raw, moment))
        .filter(|(kind, id)| kind != SYSTEM && !id.is_empty())
        .collect();
    let names = if pairs.is_empty() {
        HashMap::new()
    } else {
        (trail.resolver)(pairs.into_iter().collect()).await
    };
    let mut values = Map::new();
    for moment in &MOMENTS {
        let Some(at) = raw.get(moment.at) else {
            continue;
        };
        values.insert(moment.at.into(), at.clone());
        if raw.contains_key(moment.by_id) {
            let name = actor(&raw, moment).map(|pair| actor_name(&names, pair, language));
            values.insert(moment.by.into(), name.map_or(Value::Null, Value::String));
        }
    }
    Some(Value::Object(values))
}

/// 类型与编号都空是没有记录；有类型没编号的是程序写入。
fn actor(raw: &Map<String, Value>, moment: &Moment) -> Option<(String, String)> {
    let kind = cell_text(raw.get(moment.by_type));
    let id = cell_text(raw.get(moment.by_id));
    let id = if id == "0" { String::new() } else { id };
    (!kind.is_empty() || !id.is_empty()).then_some((kind, id))
}

fn actor_name(
    names: &HashMap<(String, String), String>,
    pair: (String, String),
    language: &impl PageLanguage,
) -> String {
    if pair.0 == SYSTEM || pair.1.is_empty() {
        return text(language, "fly-audit-log-actor-system", &[]);
    }
    match names.get(&pair).filter(|name| !name.trim().is_empty()) {
        Some(name) => name.clone(),
        None => text(
            language,
            "fly-record-trail-unknown",
            &[("id", pair.1.into())],
        ),
    }
}

/// `declared` 是资源详情自己已经写出的字段，这里不再重复。
pub(super) fn append(schema: Schema, trail: Option<&Value>, declared: &[&str]) -> Schema {
    let Some(trail) = trail else {
        return schema;
    };
    let mut list = Infolist::make(trail.clone())
        .horizontal()
        .columns(1u8)
        .columns_sm(2u8)
        .columns_lg(4u8)
        .surface(Surface::Plain);
    let mut empty = true;
    for moment in &MOMENTS {
        let present = |name: &str| trail.get(name).is_some() && !declared.contains(&name);
        if moment.at == "deleted_at" && trail.get(moment.at).is_none_or(Value::is_null) {
            continue;
        }
        if present(moment.at) {
            empty = false;
            list = list.entry(
                DateEntry::make(moment.at)
                    .label(msg(moment.at_label))
                    .viewer_time_zone(),
            );
        }
        if present(moment.by) {
            empty = false;
            list = list.entry(TextEntry::make(moment.by).label(msg(moment.by_label)));
        }
    }
    if empty {
        return schema;
    }
    schema.component(Section::make(msg("fly-record-trail")).schema(Schema::new().component(list)))
}
