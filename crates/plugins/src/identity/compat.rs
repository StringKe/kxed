//! 身份底座基础兼容与公共原语：轮换盲索引、审计主体归一化、不可见字符判定与微秒 UTC 时间戳。

use kxed_core::audit::Actor;
use kxed_core::crypto::{AppKey, AppKeyRing};
use kxed_core::{ExposeSecret, SecretString};
use kxed_utils::crypto::{hmac_sha256_hex, is_constant_time_eq, sha256_hex};
use kxed_utils::time::{
    parse_rfc3339_lenient, system_time_from_unix_micros, system_time_to_unix_micros, TimeError,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const BLIND_INDEX_DERIVE_CONTEXT: &str = "kxed.identity.blind-index.v1";

/// 微秒精度 UTC 时间戳，内部以 Unix 微秒存储，JSON 序列化为标准 UTC RFC 3339 字符串。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UtcTimestamp(i64);

impl UtcTimestamp {
    /// 读取应用时钟当前 UTC 微秒时刻，支持 `TestClock` 时间推进与冻结。
    pub fn now() -> Self {
        Self::from_system_time(kxed_core::clock::now())
    }

    /// 由 `SystemTime` 截断到微秒精度构造时间戳。
    pub fn from_system_time(time: SystemTime) -> Self {
        let micros = system_time_to_unix_micros(time).unwrap_or(0);
        Self(micros)
    }

    /// 由 Unix 微秒构造时间戳。
    pub const fn from_unix_micros(micros: i64) -> Self {
        Self(micros)
    }

    /// 由 Unix 秒构造时间戳。
    pub const fn from_unix_secs(secs: i64) -> Self {
        Self(secs.saturating_mul(1_000_000))
    }

    /// 返回有符号 Unix 微秒。
    pub const fn as_unix_micros(self) -> i64 {
        self.0
    }

    /// 返回向下取整的 Unix 秒。
    pub const fn as_unix_secs(self) -> i64 {
        self.0.div_euclid(1_000_000)
    }

    /// 转为微秒精度的 `SystemTime`。
    pub fn to_system_time(self) -> SystemTime {
        system_time_from_unix_micros(self.0).unwrap_or(UNIX_EPOCH)
    }

    /// 增加指定时长（饱和截断到微秒）。
    pub fn checked_add(self, duration: Duration) -> Self {
        let add = i64::try_from(duration.as_micros()).unwrap_or(i64::MAX);
        Self(self.0.saturating_add(add))
    }

    /// 减去指定时长（饱和截断到微秒）。
    pub fn checked_sub(self, duration: Duration) -> Self {
        let sub = i64::try_from(duration.as_micros()).unwrap_or(i64::MAX);
        Self(self.0.saturating_sub(sub))
    }

    /// 返回固定 6 位小数微秒的 UTC RFC 3339 文本（`YYYY-MM-DDTHH:MM:SS.ffffffZ`），保证 SQLite 字典序严格单调。
    pub fn to_fixed_rfc3339(self) -> String {
        let secs = self.0.div_euclid(1_000_000);
        let micros = self.0.rem_euclid(1_000_000);
        let (year, month, day, hour, min, sec) = civil_from_unix_secs(secs);
        format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{micros:06}Z")
    }

    /// 返回固定 6 位微秒的 MySQL/TiDB `DATETIME(6)` 字面量（`YYYY-MM-DD HH:MM:SS.ffffff`）。
    pub fn to_mysql_datetime6(self) -> String {
        let secs = self.0.div_euclid(1_000_000);
        let micros = self.0.rem_euclid(1_000_000);
        let (year, month, day, hour, min, sec) = civil_from_unix_secs(secs);
        format!("{year:04}-{month:02}-{day:02} {hour:02}:{min:02}:{sec:02}.{micros:06}")
    }

    /// 解析 RFC 3339 或空格分隔 UTC `DATETIME(6)` 文本。
    pub fn parse(input: &str) -> Result<Self, TimeError> {
        let time = parse_rfc3339_lenient(input)?;
        Ok(Self::from_system_time(time))
    }
}

impl fmt::Display for UtcTimestamp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_fixed_rfc3339())
    }
}

impl Serialize for UtcTimestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_fixed_rfc3339())
    }
}

impl<'de> Deserialize<'de> for UtcTimestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}

/// Howard Hinnant 算法将 Unix 秒转换为公历 UTC 年月日时分秒。
fn civil_from_unix_secs(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let sec_of_day = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    let hour = (sec_of_day / 3600) as u32;
    let min = ((sec_of_day % 3600) / 60) as u32;
    let sec = (sec_of_day % 60) as u32;
    (year, m as u32, d as u32, hour, min, sec)
}

/// 轮换盲索引密钥环：兼容主密钥与历史密钥候选集查重，合流后无缝对接 `kxed_core::crypto::BlindIndexKeyRing`。
#[derive(Clone)]
pub struct BlindIndexRing {
    current: [u8; 32],
    previous: Vec<[u8; 32]>,
}

impl fmt::Debug for BlindIndexRing {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BlindIndexRing")
            .field("previous_count", &self.previous.len())
            .finish()
    }
}

impl BlindIndexRing {
    /// 从框架 [`AppKeyRing`] 派生独立用途的盲索引密钥环，自动跟随 `app.key` 与 `app.previous_keys` 轮换。
    pub fn from_app_keyring(keyring: &AppKeyRing) -> Self {
        let derive_key = |key: &AppKey| -> [u8; 32] {
            let mut out = [0u8; 32];
            key.derive(BLIND_INDEX_DERIVE_CONTEXT, &mut out);
            out
        };
        let current = derive_key(keyring.current());
        let previous = keyring.previous().iter().map(derive_key).collect();
        Self { current, previous }
    }

    /// 由独立的原始密钥材料构造盲索引密钥环（每把密钥须至少 32 字节或经 HKDF 派生）。
    pub fn from_secrets(current: &SecretString, previous: &[SecretString]) -> Self {
        let derive_raw = |secret: &SecretString| -> [u8; 32] {
            if let Ok(app_key) = AppKey::from_bytes(secret.expose_secret().as_bytes()) {
                let mut out = [0u8; 32];
                app_key.derive(BLIND_INDEX_DERIVE_CONTEXT, &mut out);
                return out;
            }
            kxed_utils::crypto::hmac_sha256(
                BLIND_INDEX_DERIVE_CONTEXT.as_bytes(),
                secret.expose_secret().as_bytes(),
            )
        };
        Self {
            current: derive_raw(current),
            previous: previous.iter().map(derive_raw).collect(),
        }
    }

    /// 使用当前主密钥计算定长编码后的 64 字符小写十六进制盲索引（防分隔符拼接碰撞）。
    pub fn compute(&self, domain: &str, parts: &[&str]) -> String {
        let payload = encode_framed_parts(domain, parts);
        hmac_sha256_hex(&self.current, &payload)
    }

    /// 返回当前主密钥与全部历史密钥对应的候选盲索引列表（去重，供数据库 `IN (...)` 查重）。
    pub fn candidates(&self, domain: &str, parts: &[&str]) -> Vec<String> {
        let payload = encode_framed_parts(domain, parts);
        let mut out = Vec::with_capacity(1 + self.previous.len());
        out.push(hmac_sha256_hex(&self.current, &payload));
        for key in &self.previous {
            let hash = hmac_sha256_hex(key, &payload);
            if !out.contains(&hash) {
                out.push(hash);
            }
        }
        out
    }

    /// 以常量时间判断给定盲索引是否命中主密钥或任意历史轮换密钥。
    pub fn matches(&self, domain: &str, parts: &[&str], stored_hex: &str) -> bool {
        let stored_bytes = stored_hex.as_bytes();
        self.candidates(domain, parts)
            .iter()
            .any(|candidate| is_constant_time_eq(candidate.as_bytes(), stored_bytes))
    }
}

/// 长度前缀编码避免 `(a|b, c)` 与 `(a, b|c)` 发生分隔符拼接碰撞。
fn encode_framed_parts(domain: &str, parts: &[&str]) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    append_frame(&mut out, domain.as_bytes());
    for part in parts {
        append_frame(&mut out, part.as_bytes());
    }
    out
}

fn append_frame(buf: &mut Vec<u8>, bytes: &[u8]) {
    let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(bytes);
}

/// 9 列审计落库的可空操作主体戳：`*_by_type` 稳定归一化为 `'employee' | 'end_user' | 'app' | NULL`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditActorStamp {
    pub actor_id: Option<i64>,
    pub actor_type: Option<String>,
}

impl AuditActorStamp {
    /// 系统任务或无主体操作，操作人 ID 与类型均落 `NULL`。
    pub fn system() -> Self {
        Self::default()
    }

    /// 从当前请求作用域的 `kxed_core::audit::Actor` 归一化为稳定小写枚举。
    pub fn from_current_scope() -> Self {
        Self::from_actor(&kxed_core::audit::current_actor())
    }

    /// 归一化 `Actor` 到 `'employee' | 'end_user' | 'app' | NULL`（存在模拟登录时记录真实操作人）。
    pub fn from_actor(actor: &Actor) -> Self {
        let (raw_type, raw_id) = if let Some(imp) = actor.impersonator() {
            (imp.entity_type(), Some(imp.id()))
        } else {
            (actor.actor_type(), actor.id())
        };
        let normalized_type = normalize_actor_type(raw_type);
        let Some(actor_type) = normalized_type else {
            return Self::system();
        };
        let actor_id = raw_id
            .and_then(|id| id.parse::<i64>().ok())
            .filter(|id| *id > 0);
        Self {
            actor_id,
            actor_type: Some(actor_type.to_owned()),
        }
    }

    /// 显式构造已知主体戳（内部调用与测试辅助）。
    pub fn new(actor_id: Option<i64>, actor_type: Option<&str>) -> Self {
        let normalized = actor_type.and_then(normalize_actor_type);
        Self {
            actor_id: actor_id.filter(|id| *id > 0),
            actor_type: normalized.map(str::to_owned),
        }
    }
}

/// 稳定小写枚举映射：只允许 `'employee' | 'end_user' | 'app'`，系统与后台任务统一归 `None`。
pub fn normalize_actor_type(raw: &str) -> Option<&'static str> {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "employee" | "staff" | "admin" | "operator" | "fly" | "hub" => Some("employee"),
        "end_user" | "member" | "user" | "guest" | "web" | "client" | "customer" => {
            Some("end_user")
        }
        "app" | "service" | "application" | "api_client" | "bot" => Some("app"),
        "system" | "cron" | "scheduler" | "janitor" | "event" | "resident" | "" => None,
        _ => None,
    }
}

/// 不可见字符与双向控制字符判定（与 `crates/livecell/src/fly/account/invisible.txt` 逐码位对齐）。
pub fn is_invisible_or_bidi(ch: char) -> bool {
    matches!(
        ch as u32,
        0x00AD
            | 0x034F
            | 0x061C
            | 0x115F
            | 0x1160
            | 0x17B4
            | 0x17B5
            | 0x180B..=0x180F
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0x3164
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFA0
            | 0xFFF0..=0xFFF8
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0000..=0xE0FFF
    )
}

/// 生成 32 字节高熵随机令牌（64 字符小写十六进制）及其 SHA-256 哈希。
pub fn generate_opaque_token(prefix: Option<&str>) -> Result<(SecretString, String), String> {
    let raw = kxed_utils::crypto::random_bytes(32).map_err(|err| err.to_string())?;
    let body = const_hex::encode(raw);
    let full = match prefix {
        Some(p) if !p.is_empty() => format!("{p}{body}"),
        _ => body,
    };
    let hash = sha256_hex(full.as_bytes());
    Ok((SecretString::from(full), hash))
}

/// 生成随机安全戳（32 字符小写十六进制，128 位熵）。
pub fn generate_security_stamp() -> Result<String, String> {
    let raw = kxed_utils::crypto::random_bytes(16).map_err(|err| err.to_string())?;
    Ok(const_hex::encode(raw))
}

/// 计算原始令牌的 64 字符小写 SHA-256 哈希。
pub fn hash_token(raw_token: &str) -> String {
    sha256_hex(raw_token.as_bytes())
}

/// 常量时间比对两个字符串切片。
pub fn is_constant_time_str_eq(left: &str, right: &str) -> bool {
    is_constant_time_eq(left.as_bytes(), right.as_bytes())
}
