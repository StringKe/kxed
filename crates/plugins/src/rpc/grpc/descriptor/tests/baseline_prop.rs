use super::super::baseline::{
    FieldBaseline, FieldNumbersBaseline, MessageBaseline, apply_baseline,
};
use super::super::{PACKAGE, field};
use proptest::prelude::*;
use prost_types::field_descriptor_proto::{Label, Type};
use prost_types::{DescriptorProto, FileDescriptorProto};
use std::collections::{BTreeMap, BTreeSet};

const FIELD_POOL: &[&str] = &[
    "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet",
    "kilo", "lima", "mike", "november", "oscar", "papa",
];

const PROTOBUF_RESERVED_START: i32 = 19_000;
const PROTOBUF_RESERVED_END: i32 = 19_999;

#[derive(Clone, Copy, Debug)]
enum FieldSpecKind {
    String,
    Int64,
    Bool,
    RepeatedString,
}

impl FieldSpecKind {
    fn from_index(index: usize) -> Self {
        match index % 4 {
            0 => Self::String,
            1 => Self::Int64,
            2 => Self::Bool,
            _ => Self::RepeatedString,
        }
    }

    fn into_proto(self, name: &str) -> prost_types::FieldDescriptorProto {
        match self {
            Self::String => field(name, 0, None, Type::String, None, None, false),
            Self::Int64 => field(name, 0, None, Type::Int64, None, None, false),
            Self::Bool => field(name, 0, None, Type::Bool, None, None, false),
            Self::RepeatedString => field(
                name,
                0,
                Some(Label::Repeated),
                Type::String,
                None,
                None,
                false,
            ),
        }
    }
}

#[derive(Clone, Debug)]
enum EvolutionOp {
    Add { pool_idx: usize, kind_idx: usize },
    Delete { pool_idx: usize },
    ReAddDeleted { pick_idx: usize, kind_idx: usize },
    Shuffle { seed: u64 },
}

fn evolution_op_strategy() -> impl Strategy<Value = EvolutionOp> {
    prop_oneof![
        3 => (0..FIELD_POOL.len(), 0..4usize)
            .prop_map(|(pool_idx, kind_idx)| EvolutionOp::Add { pool_idx, kind_idx }),
        2 => (0..FIELD_POOL.len()).prop_map(|pool_idx| EvolutionOp::Delete { pool_idx }),
        2 => (0..FIELD_POOL.len(), 0..4usize)
            .prop_map(|(pick_idx, kind_idx)| EvolutionOp::ReAddDeleted { pick_idx, kind_idx }),
        2 => any::<u64>().prop_map(|seed| EvolutionOp::Shuffle { seed }),
    ]
}

fn build_descriptor_file(fields: &[(String, FieldSpecKind)]) -> FileDescriptorProto {
    let proto_fields = fields
        .iter()
        .map(|(name, kind)| kind.into_proto(name))
        .collect();
    FileDescriptorProto {
        name: Some("kxed/rpc.proto".to_owned()),
        package: Some(PACKAGE.to_owned()),
        message_type: vec![DescriptorProto {
            name: Some("Record".to_owned()),
            field: proto_fields,
            ..DescriptorProto::default()
        }],
        syntax: Some("proto3".to_owned()),
        ..FileDescriptorProto::default()
    }
}

fn shuffle_fields(fields: &mut [(String, FieldSpecKind)], mut state: u64) {
    let len = fields.len();
    if len < 2 {
        return;
    }
    for idx in (1..len).rev() {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let swap_idx = usize::try_from(state % (idx as u64 + 1)).unwrap_or(0);
        fields.swap(idx, swap_idx);
    }
}

fn expand_reserved_ranges(message: &DescriptorProto) -> BTreeSet<i32> {
    let mut reserved = BTreeSet::new();
    for range in &message.reserved_range {
        let start = range.start.unwrap_or(0);
        let end = range.end.unwrap_or(start);
        for number in start..end {
            reserved.insert(number);
        }
    }
    reserved
}

fn legacy_alphabetical_numbers(names: &BTreeSet<String>) -> BTreeMap<String, i32> {
    names
        .iter()
        .enumerate()
        .map(|(idx, name)| {
            (
                name.clone(),
                i32::try_from(idx + 1).expect("field index fits i32"),
            )
        })
        .collect()
}

fn apply_op(
    active: &mut Vec<(String, FieldSpecKind)>,
    deleted_names: &mut BTreeSet<String>,
    op: &EvolutionOp,
) {
    match *op {
        EvolutionOp::Add { pool_idx, kind_idx } => {
            let name = FIELD_POOL[pool_idx];
            if !active.iter().any(|(existing, _)| existing == name) {
                active.push((name.to_owned(), FieldSpecKind::from_index(kind_idx)));
                deleted_names.remove(name);
            }
        }
        EvolutionOp::Delete { pool_idx } => {
            let name = FIELD_POOL[pool_idx];
            if let Some(pos) = active.iter().position(|(existing, _)| existing == name) {
                active.remove(pos);
                deleted_names.insert(name.to_owned());
            }
        }
        EvolutionOp::ReAddDeleted { pick_idx, kind_idx } => {
            if !deleted_names.is_empty() {
                let target = deleted_names
                    .iter()
                    .nth(pick_idx % deleted_names.len())
                    .cloned()
                    .expect("non-empty deleted set");
                if !active.iter().any(|(existing, _)| existing == &target) {
                    active.push((target.clone(), FieldSpecKind::from_index(kind_idx)));
                    deleted_names.remove(&target);
                }
            }
        }
        EvolutionOp::Shuffle { seed } => {
            shuffle_fields(active, seed);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 128,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn multi_step_evolution_preserves_numbers_and_reserves_deleted(
        initial_indices in prop::collection::btree_set(0..FIELD_POOL.len(), 1..=6),
        initial_kinds in prop::collection::vec(0..4usize, FIELD_POOL.len()),
        ops in prop::collection::vec(evolution_op_strategy(), 1..=20),
    ) {
        let mut active: Vec<(String, FieldSpecKind)> = initial_indices
            .into_iter()
            .map(|idx| (FIELD_POOL[idx].to_owned(), FieldSpecKind::from_index(initial_kinds[idx])))
            .collect();
        let mut deleted_names: BTreeSet<String> = BTreeSet::new();

        let mut file = build_descriptor_file(&active);
        apply_baseline(&mut file, None).expect("initial baseline");
        let mut baseline = FieldNumbersBaseline::from_file(&file, None).expect("initial export");

        let mut ever_reserved: BTreeSet<i32> = BTreeSet::new();
        let mut historical_max: i32 = baseline.messages["Record"]
            .fields
            .values()
            .map(|field| field.number)
            .max()
            .unwrap_or(0);

        for op in &ops {
            let prev_msg = baseline.messages["Record"].clone();
            apply_op(&mut active, &mut deleted_names, op);

            let mut next_file = build_descriptor_file(&active);
            apply_baseline(&mut next_file, Some(&baseline)).expect("evolution must succeed");
            let next_baseline = FieldNumbersBaseline::from_file(&next_file, Some(&baseline))
                .expect("export next baseline");

            let serialized = next_baseline.to_pretty_json().expect("serialize baseline");
            let reparsed = FieldNumbersBaseline::parse(&serialized).expect("reparse baseline");
            prop_assert_eq!(&reparsed, &next_baseline);

            let next_msg = &next_baseline.messages["Record"];
            let proto_msg = &next_file.message_type[0];

            // 1. 保留字段编号绝对不变，已删字段编号全部进入 reserved。
            for (name, prev_field) in &prev_msg.fields {
                if let Some(next_field) = next_msg.fields.get(name) {
                    prop_assert_eq!(next_field.number, prev_field.number);
                } else {
                    prop_assert!(next_msg.reserved.contains(&prev_field.number));
                    ever_reserved.insert(prev_field.number);
                }
            }

            // 2. reserved 单调累积，与 proto descriptor 的 reserved_range 一致，且永不复用。
            prop_assert!(prev_msg.reserved.is_subset(&next_msg.reserved));
            prop_assert!(ever_reserved.is_subset(&next_msg.reserved));
            prop_assert_eq!(expand_reserved_ranges(proto_msg), next_msg.reserved.clone());

            // 3. 新增字段编号严格大于历史最大号、避开 19000..=19999，且全表无重复。
            let mut active_numbers = BTreeSet::new();
            for (name, next_field) in &next_msg.fields {
                prop_assert!(next_field.number >= 1);
                prop_assert!(
                    !(PROTOBUF_RESERVED_START..=PROTOBUF_RESERVED_END).contains(&next_field.number)
                );
                prop_assert!(!ever_reserved.contains(&next_field.number));
                prop_assert!(!next_msg.reserved.contains(&next_field.number));
                prop_assert!(active_numbers.insert(next_field.number));
                if !prev_msg.fields.contains_key(name) {
                    prop_assert!(next_field.number > historical_max);
                }
            }

            // 4. 输出字段按编号严格递增排序。
            let ordered_numbers: Vec<i32> = proto_msg.field.iter().map(|f| f.number()).collect();
            let mut sorted_numbers = ordered_numbers.clone();
            sorted_numbers.sort_unstable();
            prop_assert_eq!(ordered_numbers, sorted_numbers);

            historical_max = next_msg
                .fields
                .values()
                .map(|field| field.number)
                .chain(next_msg.reserved.iter().copied())
                .max()
                .unwrap_or(historical_max);
            baseline = next_baseline;
        }
    }

    #[test]
    fn evolution_near_protobuf_reserved_range_skips_19000_to_19999(
        base_max in 18_990_i32..=18_999_i32,
        new_count in 1_usize..=12_usize,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert(
            "anchor".to_owned(),
            FieldBaseline {
                number: base_max,
                kind: "string".to_owned(),
                repeated: false,
            },
        );
        let mut messages = BTreeMap::new();
        messages.insert(
            "Record".to_owned(),
            MessageBaseline {
                fields,
                reserved: BTreeSet::new(),
            },
        );
        let baseline = FieldNumbersBaseline {
            version: 1,
            messages,
        };

        let mut active = vec![("anchor".to_owned(), FieldSpecKind::String)];
        for idx in 0..new_count {
            active.push((format!("added_{idx:02}"), FieldSpecKind::Int64));
        }

        let mut file = build_descriptor_file(&active);
        apply_baseline(&mut file, Some(&baseline)).expect("skip reserved range");
        let next = FieldNumbersBaseline::from_file(&file, Some(&baseline)).expect("valid baseline");
        let msg = &next.messages["Record"];

        prop_assert_eq!(msg.fields["anchor"].number, base_max);
        let mut prev_num = base_max;
        for idx in 0..new_count {
            let num = msg.fields[&format!("added_{idx:02}")].number;
            prop_assert!(num > prev_num);
            prop_assert!(!(PROTOBUF_RESERVED_START..=PROTOBUF_RESERVED_END).contains(&num));
            prev_num = num;
        }
        // 当新增字段跨过 18_999 时，下一个合法号必跳至 20_000。
        if base_max + i32::try_from(new_count).unwrap() >= PROTOBUF_RESERVED_START {
            prop_assert!(msg.fields.values().any(|field| field.number == PROTOBUF_RESERVED_END + 1));
        }
    }

    #[test]
    fn legacy_alphabetical_enumerate_drifts_when_inserting_earlier_field(
        existing_indices in prop::collection::btree_set(1..FIELD_POOL.len(), 1..=10),
    ) {
        let existing_names: BTreeSet<String> = existing_indices
            .iter()
            .map(|&idx| FIELD_POOL[idx].to_owned())
            .collect();
        let inserted = FIELD_POOL[0].to_owned();
        prop_assert!(!existing_names.contains(&inserted));

        let mut expanded_names = existing_names.clone();
        expanded_names.insert(inserted.clone());

        // 对照旧逻辑（按字母序 enumerate）：在字典序最前插入字段，所有原字段号必整体 +1 漂移。
        let legacy_before = legacy_alphabetical_numbers(&existing_names);
        let legacy_after = legacy_alphabetical_numbers(&expanded_names);
        for (name, old_num) in &legacy_before {
            prop_assert_eq!(legacy_after[name], old_num + 1);
        }

        // 基线演进逻辑：原字段号 100% 保持不变，新字段号严格等于原最大号 + 1。
        let v1_fields: Vec<(String, FieldSpecKind)> = existing_names
            .iter()
            .map(|name| (name.clone(), FieldSpecKind::String))
            .collect();
        let mut v1_file = build_descriptor_file(&v1_fields);
        apply_baseline(&mut v1_file, None).expect("v1 baseline");
        let b1 = FieldNumbersBaseline::from_file(&v1_file, None).expect("v1 export");

        let v2_fields: Vec<(String, FieldSpecKind)> = expanded_names
            .iter()
            .map(|name| (name.clone(), FieldSpecKind::String))
            .collect();
        let mut v2_file = build_descriptor_file(&v2_fields);
        apply_baseline(&mut v2_file, Some(&b1)).expect("v2 baseline");
        let b2 = FieldNumbersBaseline::from_file(&v2_file, Some(&b1)).expect("v2 export");

        let b1_fields = &b1.messages["Record"].fields;
        let b2_fields = &b2.messages["Record"].fields;
        for (name, old_field) in b1_fields {
            prop_assert_eq!(b2_fields[name].number, old_field.number);
        }
        let max_v1 = b1_fields.values().map(|f| f.number).max().unwrap_or(0);
        prop_assert_eq!(b2_fields[&inserted].number, max_v1 + 1);
    }
}
