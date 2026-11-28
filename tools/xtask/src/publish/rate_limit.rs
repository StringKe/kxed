use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DEFAULT_RETRY_WAIT_SECS: u64 = 610;
pub const RETRY_SAFETY_BUFFER_SECS: u64 = 10;
pub const NEW_CRATE_BURST_LIMIT: usize = 5;
pub const NEW_CRATE_PACING_SECS: u64 = 540;
pub const EXISTING_CRATE_BURST_LIMIT: usize = 30;
pub const EXISTING_CRATE_PACING_SECS: u64 = 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetryWait {
    pub wait: Duration,
    pub retry_after: String,
    pub retry_epoch: u64,
    pub parsed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BatchAction {
    WaitAndRetry {
        wait: Duration,
        retry_after: String,
    },
    StopGracefully {
        reason: String,
        retry_after: Option<String>,
        retry_epoch: Option<u64>,
    },
}

#[derive(Default)]
pub struct PacingState {
    pub new_crates_published: usize,
    pub new_crate_throttled: bool,
    pub last_new_crate_at: Option<SystemTime>,
    pub existing_crates_published: usize,
    pub existing_crate_throttled: bool,
    pub last_existing_crate_at: Option<SystemTime>,
}

impl PacingState {
    pub fn record_success(&mut self, is_new: bool, now: SystemTime) {
        if is_new {
            self.new_crates_published += 1;
            self.last_new_crate_at = Some(now);
        } else {
            self.existing_crates_published += 1;
            self.last_existing_crate_at = Some(now);
        }
    }

    pub fn record_rate_limit(&mut self, is_new: bool) {
        if is_new {
            self.new_crate_throttled = true;
        } else {
            self.existing_crate_throttled = true;
        }
    }

    pub fn pacing_wait(&self, is_new: bool, now: SystemTime) -> Option<RetryWait> {
        let (last, interval) = if is_new
            && (self.new_crate_throttled || self.new_crates_published >= NEW_CRATE_BURST_LIMIT)
        {
            (self.last_new_crate_at?, NEW_CRATE_PACING_SECS)
        } else if !is_new
            && (self.existing_crate_throttled
                || self.existing_crates_published >= EXISTING_CRATE_BURST_LIMIT)
        {
            (self.last_existing_crate_at?, EXISTING_CRATE_PACING_SECS)
        } else {
            return None;
        };
        let target = last + Duration::from_secs(interval);
        let wait = target.duration_since(now).ok()?;
        if wait.is_zero() {
            return None;
        }
        let retry_epoch = system_time_to_epoch(target);
        Some(RetryWait {
            wait,
            retry_after: format!("epoch {retry_epoch} (leaky-bucket pacing)"),
            retry_epoch,
            parsed: true,
        })
    }
}

pub fn start_after_wait(start_after_epoch: u64, now: SystemTime) -> Option<RetryWait> {
    if start_after_epoch == 0 {
        return None;
    }
    let target = UNIX_EPOCH + Duration::from_secs(start_after_epoch);
    let wait = target.duration_since(now).ok()?;
    if wait.is_zero() {
        return None;
    }
    Some(RetryWait {
        wait,
        retry_after: format!("epoch {start_after_epoch}"),
        retry_epoch: start_after_epoch,
        parsed: true,
    })
}

pub fn system_time_to_epoch(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn is_rate_limited(output: &str) -> bool {
    let lower = output.to_ascii_lowercase();
    lower.contains("429 too many requests")
        || (lower.contains("429")
            && (lower.contains("too many") || lower.contains("try again after")))
        || lower.contains("published too many new crates")
}

pub fn is_already_uploaded(output: &str) -> bool {
    let lower = output.to_ascii_lowercase();
    lower.contains("already uploaded") || lower.contains("already exists on crates.io index")
}

pub fn compute_retry_wait(output: &str, now: SystemTime) -> RetryWait {
    if let Some((target, label)) = parse_try_again_after(output) {
        let base = target.duration_since(now).unwrap_or(Duration::ZERO);
        let wait = base + Duration::from_secs(RETRY_SAFETY_BUFFER_SECS);
        let retry_epoch = system_time_to_epoch(now + wait);
        return RetryWait {
            wait,
            retry_after: label,
            retry_epoch,
            parsed: true,
        };
    }
    let wait = Duration::from_secs(DEFAULT_RETRY_WAIT_SECS + RETRY_SAFETY_BUFFER_SECS);
    let retry_epoch = system_time_to_epoch(now + wait);
    RetryWait {
        wait,
        retry_after: format!("+{}s (fallback)", wait.as_secs()),
        retry_epoch,
        parsed: false,
    }
}

pub fn decide_after_rate_limit(
    elapsed: Duration,
    max_runtime: Option<Duration>,
    retry: &RetryWait,
) -> BatchAction {
    if let Some(budget) = max_runtime {
        if elapsed + retry.wait >= budget {
            return BatchAction::StopGracefully {
                reason: format!(
                    "waiting {}s until {} would exceed max runtime budget ({}s elapsed / {}s budget)",
                    retry.wait.as_secs(),
                    retry.retry_after,
                    elapsed.as_secs(),
                    budget.as_secs()
                ),
                retry_after: Some(retry.retry_after.clone()),
                retry_epoch: Some(retry.retry_epoch),
            };
        }
    }
    BatchAction::WaitAndRetry {
        wait: retry.wait,
        retry_after: retry.retry_after.clone(),
    }
}

pub fn parse_try_again_after(output: &str) -> Option<(SystemTime, String)> {
    let lower = output.to_ascii_lowercase();
    let marker = "try again after ";
    let idx = lower.find(marker)?;
    let tail = output[idx + marker.len()..].trim_start();
    let line = tail.lines().next().unwrap_or(tail).trim();
    let cleaned = line
        .split(['"', '}', ']', '\n', '\r'])
        .next()
        .unwrap_or(line)
        .trim()
        .trim_end_matches(['.', ',', ';', ')']);
    parse_iso_gmt(cleaned).or_else(|| parse_rfc2822(cleaned))
}

fn parse_iso_gmt(text: &str) -> Option<(SystemTime, String)> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let (date_part, time_part, tz_part) = if tokens.len() >= 2 {
        (
            tokens[0],
            tokens[1],
            tokens.get(2).copied().unwrap_or("GMT"),
        )
    } else if let Some((d, t)) = text.split_once('T') {
        (d, t.trim_end_matches('Z'), "GMT")
    } else {
        return None;
    };
    let mut d = date_part.split('-');
    let year: i64 = d.next()?.parse().ok()?;
    let month: u32 = d.next()?.parse().ok()?;
    let day: u32 = d.next()?.parse().ok()?;
    if d.next().is_some() {
        return None;
    }
    let (hour, min, sec) = parse_hms(time_part)?;
    let offset = parse_tz_offset(tz_part)?;
    let epoch = civil_to_epoch(year, month, day, hour, min, sec)? - offset;
    let time = UNIX_EPOCH.checked_add(Duration::from_secs(u64::try_from(epoch).ok()?))?;
    Some((time, format!("{date_part} {time_part} {tz_part}")))
}

fn parse_rfc2822(text: &str) -> Option<(SystemTime, String)> {
    let without_day = match text.split_once(',') {
        Some((_, rest)) => rest.trim(),
        None => text.trim(),
    };
    let tokens: Vec<&str> = without_day.split_whitespace().collect();
    if tokens.len() < 5 {
        return None;
    }
    let day: u32 = tokens[0].parse().ok()?;
    let month = parse_month(tokens[1])?;
    let year: i64 = tokens[2].parse().ok()?;
    let (hour, min, sec) = parse_hms(tokens[3])?;
    let offset = parse_tz_offset(tokens[4])?;
    let epoch = civil_to_epoch(year, month, day, hour, min, sec)? - offset;
    let time = UNIX_EPOCH.checked_add(Duration::from_secs(u64::try_from(epoch).ok()?))?;
    Some((time, tokens[..5].join(" ")))
}

fn parse_hms(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.split(':');
    let hour: u32 = parts.next()?.parse().ok()?;
    let min: u32 = parts.next()?.parse().ok()?;
    let sec: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    Some((hour, min, sec.min(59)))
}

fn parse_month(token: &str) -> Option<u32> {
    match token.to_ascii_lowercase().as_str() {
        "jan" => Some(1),
        "feb" => Some(2),
        "mar" => Some(3),
        "apr" => Some(4),
        "may" => Some(5),
        "jun" => Some(6),
        "jul" => Some(7),
        "aug" => Some(8),
        "sep" => Some(9),
        "oct" => Some(10),
        "nov" => Some(11),
        "dec" => Some(12),
        _ => None,
    }
}

fn parse_tz_offset(tz: &str) -> Option<i64> {
    match tz.to_ascii_uppercase().as_str() {
        "GMT" | "UTC" | "Z" => Some(0),
        raw if raw.len() == 5 && (raw.starts_with('+') || raw.starts_with('-')) => {
            let sign = if raw.starts_with('-') { -1 } else { 1 };
            let hours: i64 = raw[1..3].parse().ok()?;
            let mins: i64 = raw[3..5].parse().ok()?;
            if hours > 23 || mins > 59 {
                return None;
            }
            Some(sign * (hours * 3600 + mins * 60))
        }
        _ => None,
    }
}

fn civil_to_epoch(year: i64, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + i64::from(hour) * 3600 + i64::from(min) * 60 + i64::from(sec))
}
