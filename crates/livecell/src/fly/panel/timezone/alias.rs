//! 浏览器旧 IANA 时区别名归一化与内置 tzdb 校验。

use super::TimezoneError;
use jiff::tz::{TimeZone, TimeZoneDatabase};
use std::sync::LazyLock;

static TZDB: LazyLock<TimeZoneDatabase> = LazyLock::new(TimeZoneDatabase::bundled);

/// 浏览器 `Intl.DateTimeFormat().resolvedOptions().timeZone` 常见旧 IANA 别名映射表。
const LEGACY_ALIASES: &[(&str, &str)] = &[
    ("asia/calcutta", "Asia/Kolkata"),
    ("asia/saigon", "Asia/Ho_Chi_Minh"),
    ("asia/katmandu", "Asia/Kathmandu"),
    ("asia/rangoon", "Asia/Yangon"),
    ("asia/chungking", "Asia/Shanghai"),
    ("asia/chongqing", "Asia/Shanghai"),
    ("asia/harbin", "Asia/Shanghai"),
    ("asia/macao", "Asia/Macau"),
    ("asia/dacca", "Asia/Dhaka"),
    ("asia/thimbu", "Asia/Thimphu"),
    ("asia/ashkhabad", "Asia/Ashgabat"),
    ("asia/ujung_pandang", "Asia/Makassar"),
    ("prc", "Asia/Shanghai"),
    ("roc", "Asia/Taipei"),
    ("rok", "Asia/Seoul"),
    ("japan", "Asia/Tokyo"),
    ("singapore", "Asia/Singapore"),
    ("hongkong", "Asia/Hong_Kong"),
    ("us/eastern", "America/New_York"),
    ("us/central", "America/Chicago"),
    ("us/mountain", "America/Denver"),
    ("us/pacific", "America/Los_Angeles"),
    ("us/alaska", "America/Anchorage"),
    ("us/hawaii", "Pacific/Honolulu"),
    ("us/arizona", "America/Phoenix"),
    ("us/east-indiana", "America/Indiana/Indianapolis"),
    ("us/michigan", "America/Detroit"),
    ("us/indiana-starke", "America/Indiana/Knox"),
    ("us/samoa", "Pacific/Pago_Pago"),
    ("canada/eastern", "America/Toronto"),
    ("canada/central", "America/Winnipeg"),
    ("canada/mountain", "America/Edmonton"),
    ("canada/pacific", "America/Vancouver"),
    ("canada/atlantic", "America/Halifax"),
    ("canada/newfoundland", "America/St_Johns"),
    ("europe/kiev", "Europe/Kyiv"),
    ("europe/belfast", "Europe/London"),
    ("gb", "Europe/London"),
    ("gb-eire", "Europe/London"),
    ("america/buenos_aires", "America/Argentina/Buenos_Aires"),
    ("america/cordoba", "America/Argentina/Cordoba"),
    ("america/godthab", "America/Nuuk"),
    ("america/montreal", "America/Toronto"),
    ("america/indianapolis", "America/Indiana/Indianapolis"),
    ("america/louisville", "America/Kentucky/Louisville"),
    ("pacific/ponape", "Pacific/Pohnpei"),
    ("pacific/truk", "Pacific/Chuuk"),
    ("pacific/samoa", "Pacific/Pago_Pago"),
    ("brazil/east", "America/Sao_Paulo"),
    ("brazil/west", "America/Manaus"),
    ("etc/utc", "UTC"),
    ("etc/uct", "UTC"),
    ("etc/gmt", "UTC"),
    ("etc/gmt+0", "UTC"),
    ("etc/gmt-0", "UTC"),
    ("etc/gmt0", "UTC"),
    ("etc/greenwich", "UTC"),
    ("etc/universal", "UTC"),
    ("etc/zulu", "UTC"),
    ("gmt", "UTC"),
    ("gmt+0", "UTC"),
    ("gmt-0", "UTC"),
    ("gmt0", "UTC"),
    ("utc", "UTC"),
    ("uct", "UTC"),
    ("universal", "UTC"),
    ("zulu", "UTC"),
];

/// 把原始 IANA 标识归一化为规范名并校验是否存在于内置 tzdb。
pub(crate) fn normalize_iana(raw: &str) -> Result<(String, TimeZone), TimezoneError> {
    let trimmed = raw.trim();
    if !is_safe_iana_syntax(trimmed) {
        return Err(TimezoneError(raw.to_owned()));
    }
    let lowered = trimmed.to_ascii_lowercase();
    let candidate = LEGACY_ALIASES
        .iter()
        .find_map(|(alias, canonical)| (*alias == lowered).then_some(*canonical))
        .unwrap_or(trimmed);
    let zone = TZDB
        .get(candidate)
        .map_err(|_| TimezoneError(raw.to_owned()))?;
    let canonical = if candidate == "UTC" {
        "UTC".to_owned()
    } else {
        zone.iana_name().unwrap_or(candidate).to_owned()
    };
    Ok((canonical, zone))
}

/// 通过内置 tzdb 解析已规范化的 IANA 标识。
pub(crate) fn lookup_tz(iana: &str) -> TimeZone {
    TZDB.get(iana).unwrap_or(TimeZone::UTC)
}

fn is_safe_iana_syntax(value: &str) -> bool {
    if value.is_empty() || value.len() > 64 || value.contains("..") {
        return false;
    }
    value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'+'))
}
