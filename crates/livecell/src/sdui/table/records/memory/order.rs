//! 内存数据源的取值、比较与匹配规则。列闭包、筛选与排序看到的是同一套路径规则，筛选路径与列路径因此可以写同一个字符串。

use crate::sdui::table::query::SortDirection;
use crate::sdui::value::text_state;
use jiff::Timestamp;
use serde_json::{Number, Value};
use std::cmp::Ordering;

/// 2^63 与 2^64 在 IEEE-754 `f64` 中均可精确表示，用于整数与浮点的全序边界判定。
const I64_MAX_PLUS_ONE_F64: f64 = 9_223_372_036_854_775_808.0;
const U64_MAX_PLUS_ONE_F64: f64 = 18_446_744_073_709_551_616.0;

/// 数组筛选值表示「取值属于这个集合」，其余比单个值。
pub(super) fn filter_matches(actual: Option<&Value>, expected: &Value) -> bool {
    match expected {
        Value::Array(options) => {
            options.is_empty()
                || actual.is_some_and(|value| options.iter().any(|item| scalar_eq(value, item)))
        }
        _ => actual.is_some_and(|value| scalar_eq(value, expected)),
    }
}

/// 控件与地址给出的都是字符串，`defaults` 里没有这一维时也没有形状可回解：记录里是布尔或数字时，按记录的类型解读这段文字。
pub(super) fn scalar_eq(actual: &Value, expected: &Value) -> bool {
    match (actual, expected) {
        (Value::Bool(flag), Value::String(text)) => text_state(text) == Some(*flag),
        (Value::Number(_), Value::String(text)) => serde_json::from_str::<Number>(text.trim())
            .is_ok_and(|number| {
                order(
                    Some(actual),
                    Some(&Value::Number(number)),
                    SortDirection::Ascending,
                ) == Ordering::Equal
            }),
        _ => actual == expected,
    }
}

/// 预提取的轻量排序键（零堆分配），用于 Schwartzian Transform 避免在排序比较器中反复路径查找与解析。
#[derive(Clone, Copy)]
enum SortKey<'a> {
    Null,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
    Timestamp(Timestamp, &'a str),
    Str(&'a str),
    Array,
    Object,
}

impl<'a> SortKey<'a> {
    /// 缺失字段与显式 `null` 统一视作 `Null`，确保页码分页与游标分页排序一致。
    fn from_option(value: Option<&'a Value>) -> Self {
        match value {
            None | Some(Value::Null) => Self::Null,
            Some(Value::Bool(flag)) => Self::Bool(*flag),
            Some(Value::Number(num)) => Self::from_number(num),
            Some(Value::String(text)) => {
                if looks_like_timestamp(text)
                    && let Ok(ts) = text.parse::<Timestamp>()
                {
                    return Self::Timestamp(ts, text);
                }
                Self::Str(text)
            }
            Some(Value::Array(_)) => Self::Array,
            Some(Value::Object(_)) => Self::Object,
        }
    }

    fn from_number(num: &Number) -> Self {
        if let Some(i) = num.as_i64() {
            Self::Int(i)
        } else if let Some(u) = num.as_u64() {
            Self::Uint(u)
        } else {
            Self::Float(num.as_f64().unwrap_or_default())
        }
    }

    fn rank(self) -> u8 {
        match self {
            Self::Null => 0,
            Self::Bool(_) => 1,
            Self::Int(_) | Self::Uint(_) | Self::Float(_) => 2,
            Self::Timestamp(_, _) => 3,
            Self::Str(_) => 4,
            Self::Array => 5,
            Self::Object => 6,
        }
    }

    fn cmp_asc(self, other: Self) -> Ordering {
        match (self, other) {
            (Self::Null, Self::Null) => Ordering::Equal,
            (Self::Bool(l), Self::Bool(r)) => l.cmp(&r),
            (Self::Int(l), Self::Int(r)) => l.cmp(&r),
            (Self::Uint(l), Self::Uint(r)) => l.cmp(&r),
            (Self::Int(l), Self::Uint(r)) => {
                if l < 0 {
                    Ordering::Less
                } else {
                    (l as u64).cmp(&r)
                }
            }
            (Self::Uint(l), Self::Int(r)) => {
                if r < 0 {
                    Ordering::Greater
                } else {
                    l.cmp(&(r as u64))
                }
            }
            (Self::Int(l), Self::Float(r)) => compare_i64_f64(l, r),
            (Self::Float(l), Self::Int(r)) => compare_i64_f64(r, l).reverse(),
            (Self::Uint(l), Self::Float(r)) => compare_u64_f64(l, r),
            (Self::Float(l), Self::Uint(r)) => compare_u64_f64(r, l).reverse(),
            (Self::Float(l), Self::Float(r)) => normalize_zero(l).total_cmp(&normalize_zero(r)),
            (Self::Timestamp(lt, lr), Self::Timestamp(rt, rr)) => {
                lt.cmp(&rt).then_with(|| cmp_str_ci(lr, rr))
            }
            (Self::Str(l), Self::Str(r)) => cmp_str_ci(l, r),
            _ => self.rank().cmp(&other.rank()),
        }
    }

    fn cmp_with(self, other: Self, direction: SortDirection) -> Ordering {
        let ord = self.cmp_asc(other);
        match direction {
            SortDirection::Ascending => ord,
            SortDirection::Descending => ord.reverse(),
        }
    }
}

pub(super) fn order(
    left: Option<&Value>,
    right: Option<&Value>,
    direction: SortDirection,
) -> Ordering {
    SortKey::from_option(left).cmp_with(SortKey::from_option(right), direction)
}

/// Schwartzian Transform 排序：一次提取每行排序键避免比较器内重复路径查找；提供 `top_k` 时仅对前 `k` 行局部排序。
pub(super) fn sort_rows_by_specs<'a>(
    rows: &mut Vec<&'a Value>,
    specs: &[(&str, SortDirection)],
    top_k: Option<usize>,
) {
    if specs.is_empty() || rows.len() <= 1 {
        return;
    }
    if specs.len() == 1 {
        let (column, direction) = specs[0];
        let mut keyed: Vec<(SortKey<'a>, usize, &'a Value)> = rows
            .iter()
            .enumerate()
            .map(|(idx, &row)| (SortKey::from_option(value_at(row, column)), idx, row))
            .collect();
        let cmp = |left: &(SortKey<'a>, usize, &'a Value),
                   right: &(SortKey<'a>, usize, &'a Value)| {
            left.0
                .cmp_with(right.0, direction)
                .then_with(|| left.1.cmp(&right.1))
        };
        if let Some(k) = top_k.filter(|&k| k > 0 && k < keyed.len() / 2) {
            keyed.select_nth_unstable_by(k - 1, cmp);
            keyed[..k].sort_unstable_by(cmp);
        } else {
            keyed.sort_unstable_by(cmp);
        }
        rows.clear();
        rows.extend(keyed.into_iter().map(|(_, _, row)| row));
        return;
    }

    let cols = specs.len();
    let n = rows.len();
    let mut keys: Vec<SortKey<'a>> = Vec::with_capacity(n * cols);
    for &row in rows.iter() {
        for &(column, _) in specs {
            keys.push(SortKey::from_option(value_at(row, column)));
        }
    }
    let mut indices: Vec<usize> = (0..n).collect();
    let cmp = |&left: &usize, &right: &usize| {
        let l_base = left * cols;
        let r_base = right * cols;
        for (offset, &(_, direction)) in specs.iter().enumerate() {
            let ord = keys[l_base + offset].cmp_with(keys[r_base + offset], direction);
            if ord != Ordering::Equal {
                return ord;
            }
        }
        left.cmp(&right)
    };
    if let Some(k) = top_k.filter(|&k| k > 0 && k < n / 2) {
        indices.select_nth_unstable_by(k - 1, cmp);
        indices[..k].sort_unstable_by(cmp);
    } else {
        indices.sort_unstable_by(cmp);
    }
    let reordered: Vec<&'a Value> = indices.into_iter().map(|idx| rows[idx]).collect();
    *rows = reordered;
}

#[inline]
fn normalize_zero(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

fn compare_i64_f64(i: i64, f: f64) -> Ordering {
    if f.is_nan() {
        return Ordering::Less;
    }
    if f < i64::MIN as f64 {
        return Ordering::Greater;
    }
    if f >= I64_MAX_PLUS_ONE_F64 {
        return Ordering::Less;
    }
    let trunc = f.trunc() as i64;
    let fract = f.fract();
    i.cmp(&trunc).then_with(|| {
        if fract == 0.0 {
            Ordering::Equal
        } else if fract > 0.0 {
            Ordering::Less
        } else {
            Ordering::Greater
        }
    })
}

fn compare_u64_f64(u: u64, f: f64) -> Ordering {
    if f.is_nan() {
        return Ordering::Less;
    }
    if f < 0.0 {
        return Ordering::Greater;
    }
    if f >= U64_MAX_PLUS_ONE_F64 {
        return Ordering::Less;
    }
    let trunc = f.trunc() as u64;
    let fract = f.fract();
    u.cmp(&trunc).then_with(|| {
        if fract == 0.0 {
            Ordering::Equal
        } else {
            Ordering::Less
        }
    })
}

/// 零堆分配大小写无关字符串比较：ASCII 走字节快路径，非 ASCII 走字符小写迭代器回退，相等时按原串稳定打破平局。
fn cmp_str_ci(left: &str, right: &str) -> Ordering {
    let ord = if left.is_ascii() && right.is_ascii() {
        left.bytes()
            .map(|b| b.to_ascii_lowercase())
            .cmp(right.bytes().map(|b| b.to_ascii_lowercase()))
    } else {
        left.chars()
            .flat_map(char::to_lowercase)
            .cmp(right.chars().flat_map(char::to_lowercase))
    };
    ord.then_with(|| left.cmp(right))
}

/// 最短 RFC 3339 形态为 `YYYY-MM-DDTHH:MM:SSZ`（20 字节），先用常量次字节判定快速过滤普通字符串。
#[inline]
fn looks_like_timestamp(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() >= 20
        && b[4] == b'-'
        && b[7] == b'-'
        && matches!(b[10], b'T' | b't' | b' ')
        && b[13] == b':'
        && b[16] == b':'
        && b[0].is_ascii_digit()
}

pub(super) fn scalars(row: &Value) -> impl Iterator<Item = String> + '_ {
    row.as_object()
        .into_iter()
        .flat_map(|fields| fields.values())
        .filter(|value| !value.is_object() && !value.is_array())
        .map(scalar_text)
}

pub(super) fn scalar_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// 记录内路径求值：先整键命中，再按点路径逐段下钻，数组段用序号。
pub(super) fn value_at<'a>(record: &'a Value, path: &str) -> Option<&'a Value> {
    if let Value::Object(fields) = record
        && let Some(value) = fields.get(path)
    {
        return Some(value);
    }
    path.split('.')
        .try_fold(record, |value, segment| match value {
            Value::Object(fields) => fields.get(segment),
            Value::Array(items) => segment
                .parse::<usize>()
                .ok()
                .and_then(|index| items.get(index)),
            _ => None,
        })
}
