//! 进程内倒排索引：写入时按 `searchable_fields` 增量维护 `token -> { doc_id -> tf }`，查询时从最短倒排链求交并局部排序。

use super::{matching, text};
use crate::search::{IndexSchema, OperationOutcome, SearchRequest};
use serde_json::Value;
use std::collections::HashMap;

pub(super) struct MemoryIndex {
    pub(super) schema: IndexSchema,
    entries: HashMap<String, EntryMeta>,
    docs: Vec<Option<DocSlot>>,
    free_ids: Vec<u32>,
    postings: HashMap<String, HashMap<u32, u32>>,
}

/// 删除操作保留携带版本号的墓碑，以识别并丢弃乱序到达的低版本 upsert。
struct EntryMeta {
    version: u64,
    doc_id: Option<u32>,
}

struct DocSlot {
    key: String,
    int_key: Option<i64>,
    document: Value,
    token_freqs: Vec<(String, u32)>,
}

impl MemoryIndex {
    pub(super) fn new(schema: IndexSchema) -> Self {
        Self {
            schema,
            entries: HashMap::new(),
            docs: Vec::new(),
            free_ids: Vec::new(),
            postings: HashMap::new(),
        }
    }

    pub(super) fn update_schema(&mut self, schema: IndexSchema) {
        let searchable_changed = self.schema.searchable_fields() != schema.searchable_fields();
        self.schema = schema;
        if !searchable_changed {
            return;
        }
        self.postings.clear();
        let fields = self.schema.searchable_fields();
        for (idx, slot) in self.docs.iter_mut().enumerate() {
            let Some(slot) = slot.as_mut() else {
                continue;
            };
            let doc_id = idx as u32;
            slot.token_freqs = text::term_freqs(&slot.document, fields);
            for (token, freq) in &slot.token_freqs {
                self.postings
                    .entry(token.clone())
                    .or_default()
                    .insert(doc_id, *freq);
            }
        }
    }

    pub(super) fn write(
        &mut self,
        key: &str,
        version: u64,
        document: Option<Value>,
    ) -> OperationOutcome {
        if self
            .entries
            .get(key)
            .is_some_and(|entry| entry.version >= version)
        {
            return OperationOutcome::Ignored;
        }
        if let Some(old_id) = self.entries.get(key).and_then(|entry| entry.doc_id) {
            self.remove_doc(old_id);
        }
        let doc_id = document.map(|doc| self.insert_doc(key, doc));
        self.entries
            .insert(key.to_owned(), EntryMeta { version, doc_id });
        OperationOutcome::Applied
    }

    #[cfg(feature = "analytics")]
    pub(super) fn documents(&self) -> impl Iterator<Item = &Value> {
        self.docs
            .iter()
            .filter_map(|slot| slot.as_ref().map(|slot| &slot.document))
    }

    pub(super) fn search(&self, request: &SearchRequest) -> (Vec<String>, u64) {
        let terms = text::tokenize(request.query_text());
        let mut matched: Vec<(&DocSlot, u32)> = if terms.is_empty() {
            self.docs
                .iter()
                .flatten()
                .filter(|slot| {
                    request
                        .all_filters()
                        .all(|filter| matching::matches(&slot.document, filter))
                })
                .map(|slot| (slot, 0))
                .collect()
        } else {
            self.search_terms(&terms, request)
        };
        let total = matched.len() as u64;
        let offset = request.offset() as usize;
        let limit = request.limit() as usize;
        if offset >= matched.len() || limit == 0 {
            return (Vec::new(), total);
        }
        let sorts = request.sorts();
        let cmp = |left: &(&DocSlot, u32), right: &(&DocSlot, u32)| {
            matching::by_sorts(&left.0.document, &right.0.document, sorts)
                .then_with(|| right.1.cmp(&left.1))
                .then_with(|| {
                    matching::by_parsed_key(
                        left.0.int_key,
                        &left.0.key,
                        right.0.int_key,
                        &right.0.key,
                    )
                })
        };
        let need = offset.saturating_add(limit).min(matched.len());
        if need < matched.len() {
            matched.select_nth_unstable_by(need - 1, cmp);
            matched.truncate(need);
        }
        matched.sort_unstable_by(cmp);
        let keys = matched
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(slot, _)| slot.key.clone())
            .collect();
        (keys, total)
    }

    fn search_terms(&self, terms: &[String], request: &SearchRequest) -> Vec<(&DocSlot, u32)> {
        let mut weights: HashMap<&str, u32> = HashMap::with_capacity(terms.len());
        for term in terms {
            *weights.entry(term.as_str()).or_insert(0) += 1;
        }
        let mut lists: Vec<(&HashMap<u32, u32>, u32)> = Vec::with_capacity(weights.len());
        for (term, weight) in weights {
            let Some(postings) = self.postings.get(term) else {
                return Vec::new();
            };
            if postings.is_empty() {
                return Vec::new();
            }
            lists.push((postings, weight));
        }
        lists.sort_unstable_by_key(|(postings, _)| postings.len());
        let Some(((shortest, shortest_weight), rest)) = lists.split_first() else {
            return Vec::new();
        };
        let mut matched = Vec::with_capacity(shortest.len());
        'docs: for (&doc_id, &tf) in *shortest {
            let mut score = tf.saturating_mul(*shortest_weight);
            for &(other, weight) in rest {
                let Some(&other_tf) = other.get(&doc_id) else {
                    continue 'docs;
                };
                score = score.saturating_add(other_tf.saturating_mul(weight));
            }
            let Some(slot) = self.docs.get(doc_id as usize).and_then(Option::as_ref) else {
                continue;
            };
            if request
                .all_filters()
                .all(|filter| matching::matches(&slot.document, filter))
            {
                matched.push((slot, score));
            }
        }
        matched
    }

    fn insert_doc(&mut self, key: &str, document: Value) -> u32 {
        let token_freqs = text::term_freqs(&document, self.schema.searchable_fields());
        let doc_id = self.free_ids.pop().unwrap_or_else(|| {
            let id = self.docs.len() as u32;
            self.docs.push(None);
            id
        });
        for (token, freq) in &token_freqs {
            self.postings
                .entry(token.clone())
                .or_default()
                .insert(doc_id, *freq);
        }
        self.docs[doc_id as usize] = Some(DocSlot {
            key: key.to_owned(),
            int_key: key.parse::<i64>().ok(),
            document,
            token_freqs,
        });
        doc_id
    }

    fn remove_doc(&mut self, doc_id: u32) {
        let Some(slot) = self.docs.get_mut(doc_id as usize).and_then(Option::take) else {
            return;
        };
        for (token, _) in slot.token_freqs {
            if let Some(postings) = self.postings.get_mut(&token) {
                postings.remove(&doc_id);
                if postings.is_empty() {
                    self.postings.remove(&token);
                }
            }
        }
        self.free_ids.push(doc_id);
    }
}
