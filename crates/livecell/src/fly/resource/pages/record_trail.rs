//! 详情页标题下的「某某 创建于、更新于」：从记录的审计列取时间与操作人，资源不用各写一份。

use crate::fly::i18n::text;
use crate::fly::ops::AuditActorBatchResolver;
use crate::fly::panel::PanelDefaults;
use crate::fly::resource::ResourceContract;
use crate::sdui::temporal::normalize_temporal_value;
use crate::sdui::{
    Language, Lazy, PageLanguage, RenderSink, RenderSsr, SchemaNode, TimeDisplay, TimestampUnit,
    cell_text,
};
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::sync::Arc;

const SYSTEM: &str = "system";
/// 句子里时间的占位：译文决定时间放在哪，渲染时在这里断开换成 `<time>`。
const TIME_MARK: char = '\u{0}';

struct Moment {
    at: &'static str,
    by_id: &'static str,
    by_type: &'static str,
    by: &'static str,
    sentence: &'static str,
}

static MOMENTS: [Moment; 3] = [
    Moment {
        at: "created_at",
        by_id: "created_by_id",
        by_type: "created_by_type",
        by: "created_by",
        sentence: "fly-record-trail-created",
    },
    Moment {
        at: "updated_at",
        by_id: "updated_by_id",
        by_type: "updated_by_type",
        by: "updated_by",
        sentence: "fly-record-trail-updated",
    },
    Moment {
        at: "deleted_at",
        by_id: "deleted_by_id",
        by_type: "deleted_by_type",
        by: "deleted_by",
        sentence: "fly-record-trail-deleted",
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

/// 已经发生的一件事，句子按页面语言拼好，在时间处断成前后两段。
#[derive(Clone)]
pub(super) struct Stamp {
    moment: &'static Moment,
    has_actor: bool,
    at: String,
    before: String,
    after: String,
}

/// 面板没打开时为空。没有时间的一项不出，记录里没有操作人列的只写时间。
pub(super) async fn load(raw: Value, language: &impl PageLanguage) -> Vec<Stamp> {
    let Some(trail) = PanelDefaults::current().current_record_trail().cloned() else {
        return Vec::new();
    };
    let Value::Object(raw) = raw else {
        return Vec::new();
    };
    let pairs: BTreeSet<_> = MOMENTS
        .iter()
        .filter_map(|moment| actor(&raw, moment))
        .filter(|pair| !is_system(pair))
        .collect();
    let names = if pairs.is_empty() {
        HashMap::new()
    } else {
        (trail.resolver)(pairs.into_iter().collect()).await
    };
    MOMENTS
        .iter()
        .filter_map(|moment| {
            let state = cell_text(raw.get(moment.at));
            let at = normalize_temporal_value(raw.get(moment.at), &state, TimestampUnit::Auto);
            if at.is_empty() {
                return None;
            }
            let pair = actor(&raw, moment);
            let (kind, name) = match &pair {
                None => ("none", String::new()),
                Some(pair) if is_system(pair) => (SYSTEM, String::new()),
                Some(pair) => ("person", person_name(&names, pair, language)),
            };
            let args = [
                ("actor", kind.into()),
                ("name", name.into()),
                ("at", TIME_MARK.to_string().into()),
            ];
            let sentence = text(language, moment.sentence, &args);
            let (before, after) = sentence
                .split_once(TIME_MARK)
                .unwrap_or((sentence.as_str(), ""));
            Some(Stamp {
                moment,
                has_actor: pair.is_some(),
                at,
                before: before.to_owned(),
                after: after.to_owned(),
            })
        })
        .collect()
}

/// 记录没有操作人列才是无从得知；有列而没有编号的是程序写入，迁移与种子数据常把两列都留空。
fn actor(raw: &Map<String, Value>, moment: &Moment) -> Option<(String, String)> {
    let (kind, id) = (raw.get(moment.by_type), raw.get(moment.by_id));
    if kind.is_none() && id.is_none() {
        return None;
    }
    let id = cell_text(id);
    let id = if id == "0" { String::new() } else { id };
    Some((cell_text(kind), id))
}

fn is_system((kind, id): &(String, String)) -> bool {
    kind == SYSTEM || id.is_empty()
}

fn person_name(
    names: &HashMap<(String, String), String>,
    pair: &(String, String),
    language: &impl PageLanguage,
) -> String {
    match names.get(pair).filter(|name| !name.trim().is_empty()) {
        Some(name) => name.clone(),
        None => text(
            language,
            "fly-record-trail-unknown",
            &[("id", pair.1.as_str().into())],
        ),
    }
}

/// 资源详情自己已经写出时间、又没有另外的操作人可说的一项不再重复。
pub(super) fn line<R: ResourceContract>(
    stamps: &[Stamp],
    record: &Value,
    language: &Language,
) -> Option<SchemaNode> {
    if stamps.is_empty() {
        return None;
    }
    let detail = R::infolist(record);
    let declared = detail.entry_names();
    let shown: Vec<Stamp> = stamps
        .iter()
        .filter(|stamp| {
            let names_actor = stamp.has_actor && !declared.contains(&stamp.moment.by);
            names_actor || !declared.contains(&stamp.moment.at)
        })
        .cloned()
        .collect();
    if shown.is_empty() {
        return None;
    }
    let separator = text(language, "fly-record-trail-separator", &[]);
    Some(SchemaNode::view(Lazy(move |sink: &mut RenderSink<'_>| {
        for (index, stamp) in shown.iter().enumerate() {
            if index > 0 {
                sink.buf.push_escaped(&separator);
            }
            sink.buf.push_escaped(&stamp.before);
            TimeDisplay::iso(stamp.at.as_str())
                .minute_precision()
                .render_to(sink);
            sink.buf.push_escaped(&stamp.after);
        }
    })))
}
