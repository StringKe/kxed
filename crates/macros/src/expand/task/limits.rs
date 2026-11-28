use super::args::{Arguments, Rate};
use super::signature::Mode;
use proc_macro2::Span;
use syn::{LitInt, LitStr};

const RATE_FORM: &str = "task rate must be a count of at least 1 per window of 1ms..=24h in whole milliseconds; write rate = \"60/1m\", \"10/s\" or \"500/30s\"";
const CONCURRENCY_FORM: &str =
    "task global_concurrency must be 1..=1024; write global_concurrency = 2";
const SLOW_FORM: &str = "task slow must be 0s to turn the slow attempt log off for this task, or 1ms..=24h in whole milliseconds; write slow = \"5s\"";

/// 窗口只写单位时按 1 个单位算，`"10/s"` 与 `"10/1s"` 相同；时长由 `kxed_duration` 解析，展开成毫秒常量。
pub(super) fn parse_rate(value: LitStr) -> syn::Result<Rate> {
    let text = value.value();
    let invalid = || syn::Error::new_spanned(&value, RATE_FORM);
    let (count, window) = text.split_once('/').ok_or_else(invalid)?;
    let limit = count
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|limit| *limit > 0)
        .ok_or_else(invalid)?;
    let window = window.trim();
    let window = if window.starts_with(|character: char| character.is_ascii_digit()) {
        window.to_owned()
    } else {
        format!("1{window}")
    };
    let duration = kxed_duration::parse_duration(&window).map_err(|_| invalid())?;
    let window_ms = u64::try_from(duration.as_millis()).map_err(|_| invalid())?;
    if duration.subsec_nanos() % 1_000_000 != 0 || !(1..=86_400_000).contains(&window_ms) {
        return Err(invalid());
    }
    Ok(Rate { limit, window_ms })
}

pub(super) fn parse_global_concurrency(value: LitInt) -> syn::Result<u32> {
    value
        .base10_parse::<u32>()
        .ok()
        .filter(|slots| (1..=1024).contains(slots))
        .ok_or_else(|| syn::Error::new_spanned(&value, CONCURRENCY_FORM))
}

/// 与 `tasks.slow_threshold` 同一范围；展开成毫秒常量。
pub(super) fn parse_slow(value: LitStr) -> syn::Result<u64> {
    let invalid = || syn::Error::new_spanned(&value, SLOW_FORM);
    let duration = kxed_duration::parse_duration(value.value().trim()).map_err(|_| invalid())?;
    let millis = u64::try_from(duration.as_millis()).map_err(|_| invalid())?;
    let whole = duration.subsec_nanos() % 1_000_000 == 0;
    if whole && (millis == 0 || (1..=86_400_000).contains(&millis)) {
        Ok(millis)
    } else {
        Err(invalid())
    }
}

/// 死信与队列只属于 normal：图的根只跑一次，排队落在 child 上；报错指向具体参数。
pub(super) fn validate_arguments(arguments: &Arguments, mode: Mode) -> syn::Result<()> {
    if mode == Mode::Normal {
        return Ok(());
    }
    let forbidden = |span: Span, message: &str| Err(syn::Error::new(span, message));
    if let Some(span) = arguments.dead_letter {
        return forbidden(span, "#[task] dead_letter applies to standalone NormalTask only; Map and MapReduce graphs never enter dead letters, a failed child is counted in the graph report and a child declaring dead_letter is rejected at registration; remove dead_letter");
    }
    if let Some(queue) = &arguments.queue {
        return Err(syn::Error::new_spanned(
            queue,
            "#[task] queue applies to NormalTask only; put it on the child task or remove it",
        ));
    }
    if let Some(span) = arguments
        .rate
        .as_ref()
        .map(|(_, s)| *s)
        .or_else(|| arguments.global_concurrency.map(|(_, s)| s))
    {
        return forbidden(span, "#[task] rate and global_concurrency apply to NormalTask only; the graph root runs once, so put them on the child task or remove them");
    }
    if let Some((_, span)) = arguments.slow_ms {
        return forbidden(span, "#[task] slow applies to NormalTask attempts only; put it on the child task or remove it");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rate(text: &str) -> syn::Result<(u32, u64)> {
        let literal = LitStr::new(text, proc_macro2::Span::call_site());
        parse_rate(literal).map(|rate| (rate.limit, rate.window_ms))
    }

    #[test]
    fn rates_read_a_count_per_window() {
        assert_eq!(rate("60/1m").unwrap(), (60, 60_000));
        assert_eq!(rate("10/s").unwrap(), (10, 1_000));
        assert_eq!(rate(" 500 / 30s ").unwrap(), (500, 30_000));
        assert_eq!(rate("1/24h").unwrap(), (1, 86_400_000));
        for invalid in ["60", "0/1m", "-1/1m", "60/", "60/1us", "60/25h", "60/1x"] {
            let error = rate(invalid).unwrap_err().to_string();
            assert!(error.contains("rate = \"60/1m\""), "{invalid}: {error}");
        }
    }

    #[test]
    fn slow_threshold_is_zero_or_whole_milliseconds_up_to_a_day() {
        let slow = |text: &str| parse_slow(LitStr::new(text, proc_macro2::Span::call_site()));
        assert_eq!(slow("5s").unwrap(), 5_000);
        assert_eq!(slow("0s").unwrap(), 0);
        assert_eq!(slow("1ms").unwrap(), 1);
        assert_eq!(slow("24h").unwrap(), 86_400_000);
        for invalid in ["", "5", "500us", "1500us", "25h", "soon"] {
            let error = slow(invalid).unwrap_err().to_string();
            assert!(error.contains("slow = \"5s\""), "{invalid}: {error}");
        }
    }

    #[test]
    fn global_concurrency_is_bounded() {
        let literal = |text: &str| LitInt::new(text, proc_macro2::Span::call_site());
        assert_eq!(parse_global_concurrency(literal("2")).unwrap(), 2);
        assert_eq!(parse_global_concurrency(literal("1024")).unwrap(), 1024);
        for invalid in ["0", "1025"] {
            assert!(parse_global_concurrency(literal(invalid)).is_err());
        }
    }
}
