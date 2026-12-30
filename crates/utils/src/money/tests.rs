//! `money` 模块单元测试与 proptest：覆盖多币种解析/格式化往返、防精度丢失、跨币种拒算与溢出保护。

use super::{
    Currency, Money, MoneyError, format_minor_grouped_i64, format_minor_grouped_i128,
    format_minor_ungrouped_i64, format_summary_i128, parse_minor_units_i64, parse_minor_units_i128,
};
use proptest::prelude::*;

const fn ccy(code: &str) -> Currency {
    Currency::from_static(code)
}

#[test]
fn currency_lookup_and_metadata_cover_all_builtin_currencies() {
    let all: Vec<Currency> = Currency::builtin().collect();
    assert!(all.len() >= 155);
    let mut prev: Option<Currency> = None;
    for currency in all {
        let code = currency.code();
        if let Some(last) = prev {
            assert!(
                last.code() < code,
                "Currency::builtin() must be strictly sorted: {} vs {code}",
                last.code()
            );
        }
        prev = Some(currency);
        assert!(currency.is_builtin());
        assert_eq!(Currency::from_code(code), Ok(currency));
        assert_eq!(
            Currency::from_code(&format!("  {}  ", code.to_lowercase())),
            Ok(currency)
        );
        assert!(!currency.symbol().is_empty());
        assert!(matches!(currency.decimals(), 0 | 2 | 3));
    }
    assert_eq!(ccy("JPY").decimals(), 0);
    assert_eq!(ccy("KRW").decimals(), 0);
    assert_eq!(ccy("VND").decimals(), 0);
    assert_eq!(ccy("CLP").decimals(), 0);
    assert_eq!(ccy("USD").decimals(), 2);
    assert_eq!(ccy("BRL").decimals(), 2);
    assert_eq!(ccy("INR").decimals(), 2);
    assert_eq!(ccy("PKR").decimals(), 2);
    assert_eq!(ccy("BDT").decimals(), 2);
    assert_eq!(ccy("MXN").decimals(), 2);
    assert_eq!(ccy("COP").decimals(), 2);
    assert_eq!(ccy("NGN").decimals(), 2);
    assert_eq!(ccy("USDT").decimals(), 2);
    assert_eq!(ccy("USDC").decimals(), 2);
    for three_dec in [
        ccy("KWD"),
        ccy("BHD"),
        ccy("OMR"),
        ccy("JOD"),
        ccy("TND"),
        ccy("IQD"),
        ccy("LYD"),
    ] {
        assert_eq!(
            three_dec.decimals(),
            3,
            "{three_dec:?} should have 3 decimals"
        );
    }
    assert!(ccy("USDT").is_symbol_suffix());
    assert!(ccy("USDC").is_symbol_suffix());
    assert!(!ccy("USD").is_symbol_suffix());
    assert_eq!(
        Currency::from_code("XYZ"),
        Err(MoneyError::UnknownCurrency {
            code: "XYZ".to_owned()
        })
    );
}

#[test]
fn iso4217_global_currencies_and_three_decimal_minor_units_format_accurately() {
    let pkr = Money::from_minor(621_180_000, ccy("PKR"));
    assert_eq!(pkr.format_with_symbol(), "PKR 6,211,800.00");
    assert_eq!(pkr.format_with_code(), "PKR 6,211,800.00");
    assert_eq!(pkr.format_signed(), "+PKR 6,211,800.00");

    let bdt = Money::parse("1234.50", ccy("BDT")).unwrap();
    assert_eq!(bdt.format_with_symbol(), "৳1,234.50");

    let mxn = Money::parse("-9876.54", ccy("MXN")).unwrap();
    assert_eq!(mxn.format_with_symbol(), "-MX$9,876.54");

    let cop = Money::parse("50000.00", ccy("COP")).unwrap();
    assert_eq!(cop.format_with_symbol(), "CO$50,000.00");

    let ngn = Money::parse("2500.00", ccy("NGN")).unwrap();
    assert_eq!(ngn.format_with_symbol(), "₦2,500.00");

    let vnd = Money::parse("150000", ccy("VND")).unwrap();
    assert_eq!(vnd.amount(), 150_000);
    assert_eq!(vnd.format_with_symbol(), "₫150,000");
    assert_eq!(
        Money::parse("150.5", ccy("VND")),
        Err(MoneyError::TooManyDecimalPlaces { max: 0, actual: 1 })
    );

    let kwd = Money::parse("12.345", ccy("KWD")).unwrap();
    assert_eq!(kwd.amount(), 12_345);
    assert_eq!(kwd.format_plain(), "12.345");
    assert_eq!(kwd.format_plain_ungrouped(), "12.345");
    assert_eq!(kwd.format_with_symbol(), "KWD 12.345");
    assert_eq!(kwd.format_signed(), "+KWD 12.345");
    assert_eq!(
        Money::parse("12.3456", ccy("KWD")),
        Err(MoneyError::TooManyDecimalPlaces { max: 3, actual: 4 })
    );

    let usdc = Money::parse("100.25", ccy("USDC")).unwrap();
    assert_eq!(usdc.format_with_symbol(), "100.25 USDC");
}

#[test]
fn every_currency_accepts_surrounding_unicode_whitespace_only() {
    for currency in Currency::builtin() {
        let code = currency.code().to_ascii_lowercase();
        for space in ["\t", "\r\n", "\u{a0}", "\u{2003}", "\u{3000}"] {
            let padded = format!("{space}{code}{space}");
            assert_eq!(Currency::from_code(&padded), Ok(currency));
            assert_eq!(Currency::custom(&padded), Ok(currency));
            let (initial, rest) = code.split_at(1);
            let embedded = format!("{initial}{space}{rest}");
            assert!(Currency::from_code(&embedded).is_err());
            assert!(Currency::custom(&embedded).is_err());
        }
    }
}

#[test]
fn custom_currency_retains_code_prefix_and_rejects_invalid_or_xss_codes() {
    let xyz = Currency::custom(" xyz ").unwrap();
    assert_eq!(xyz.code(), "XYZ");
    assert_eq!(xyz.symbol(), "XYZ");
    assert_eq!(xyz.decimals(), 2);
    assert!(!xyz.is_builtin());
    assert!(!xyz.is_symbol_suffix());

    let money = Money::parse("12.34", xyz).unwrap();
    assert_eq!(money.format_with_symbol(), "XYZ 12.34");
    assert_eq!(money.format_with_code(), "XYZ 12.34");
    assert_eq!(money.format_signed(), "+XYZ 12.34");
    assert_eq!(
        Money::from_minor(-1234, xyz).format_with_symbol(),
        "-XYZ 12.34"
    );

    // 合法 2-8 位字母数字与 serde / FromStr 往返
    let pts: Currency = "pts2026".parse().unwrap();
    assert_eq!(pts.code(), "PTS2026");
    let json = serde_json::to_string(&Money::from_minor(500, pts)).unwrap();
    assert!(json.contains("\"PTS2026\""), "{json}");
    let decoded: Money = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, Money::from_minor(500, pts));

    let jpy_ws = Currency::custom("\tJPY\t").unwrap();
    assert_eq!(jpy_ws, ccy("JPY"));
    assert_eq!(jpy_ws.decimals(), 0);
    assert_eq!(Currency::from_code("\t jpy \n"), Ok(ccy("JPY")));
    assert_eq!(Currency::custom(" USD\r\n").unwrap(), ccy("USD"));

    // 传入内置标准码给 custom 时自动复用标准元数据
    let kwd = Currency::custom("kwd").unwrap();
    assert_eq!(kwd, ccy("KWD"));
    assert!(kwd.is_builtin());
    assert_eq!(kwd.decimals(), 3);

    // 拒绝非法长度、内部空白与 XSS 载荷
    for bad in [
        "",
        " ",
        "A",
        "ABCDEFGHI",
        "US D",
        "US\nD",
        "US\tD",
        "<script>",
        "USD<",
        "USD>",
        "PKR\"'",
        "€€",
    ] {
        assert!(
            matches!(
                Currency::custom(bad),
                Err(MoneyError::InvalidCurrencyCode { .. })
            ),
            "invalid custom currency should fail: {bad:?}"
        );
    }
}

#[test]
fn parse_and_format_exact_without_float_precision_loss() {
    let usd = Money::parse("0.10", ccy("USD"))
        .unwrap()
        .checked_add(Money::parse("0.20", ccy("USD")).unwrap())
        .unwrap();
    assert_eq!(usd.amount(), 30);
    assert_eq!(usd.format_plain(), "0.30");
    assert_eq!(usd.format_with_symbol(), "$0.30");
    assert_eq!(usd.format_signed(), "+$0.30");

    let large = Money::parse("90,071,992,547,409.93", ccy("USD")).unwrap();
    assert_eq!(large.amount(), 9_007_199_254_740_993);
    assert_eq!(large.format_plain(), "90,071,992,547,409.93");
    assert_eq!(large.format_plain_ungrouped(), "90071992547409.93");

    let brl = Money::parse("-1,234.5", ccy("BRL")).unwrap();
    assert_eq!(brl.amount(), -123_450);
    assert_eq!(brl.format_with_symbol(), "-R$1,234.50");
    assert_eq!(brl.format_with_code(), "-BRL 1,234.50");
    assert_eq!(brl.format_signed(), "-R$1,234.50");

    let jpy = Money::parse("+1,500", ccy("JPY")).unwrap();
    assert_eq!(jpy.amount(), 1_500);
    assert_eq!(jpy.format_with_symbol(), "¥1,500");
    assert_eq!(jpy.format_signed(), "+¥1,500");

    let usdt = Money::parse("2500.75", ccy("USDT")).unwrap();
    assert_eq!(usdt.format_with_symbol(), "2,500.75 USDT");
    assert_eq!(usdt.format_signed(), "+2,500.75 USDT");

    let neg_zero = Money::parse("-0.00", ccy("USD")).unwrap();
    assert!(neg_zero.is_zero());
    assert_eq!(neg_zero.format_signed(), "$0.00");
}

#[test]
fn parse_rejects_scientific_notation_nan_bad_commas_and_excess_decimals() {
    for invalid in [
        "",
        "   ",
        "-",
        "+",
        ".",
        ".50",
        "12.",
        "1e5",
        "1E2",
        "1.2e3",
        "NaN",
        "inf",
        "-Infinity",
        "1,23",
        "12,34.56",
        ",100",
        "1,,000",
        "1,000,00.00",
        "$12.34",
        "12.34.56",
        "12_34",
    ] {
        assert_eq!(
            Money::parse(invalid, ccy("USD")),
            Err(MoneyError::InvalidFormat),
            "input should fail: {invalid:?}"
        );
    }

    assert_eq!(
        Money::parse("12.345", ccy("USD")),
        Err(MoneyError::TooManyDecimalPlaces { max: 2, actual: 3 })
    );
    assert_eq!(
        Money::parse("100.5", ccy("JPY")),
        Err(MoneyError::TooManyDecimalPlaces { max: 0, actual: 1 })
    );
}

#[test]
fn i64_min_and_max_boundaries_and_overflow_protection() {
    let min_usd = Money::from_minor(i64::MIN, ccy("USD"));
    let min_plain = min_usd.format_plain();
    assert_eq!(min_plain, "-92,233,720,368,547,758.08");
    assert_eq!(Money::parse(&min_plain, ccy("USD")), Ok(min_usd));
    assert_eq!(min_usd.checked_neg(), Err(MoneyError::Overflow));
    assert_eq!(min_usd.checked_abs(), Err(MoneyError::Overflow));

    let max_usd = Money::from_minor(i64::MAX, ccy("USD"));
    let max_plain = max_usd.format_plain();
    assert_eq!(max_plain, "92,233,720,368,547,758.07");
    assert_eq!(Money::parse(&max_plain, ccy("USD")), Ok(max_usd));
    assert_eq!(
        max_usd.checked_add(Money::from_minor(1, ccy("USD"))),
        Err(MoneyError::Overflow)
    );
    assert_eq!(
        min_usd.checked_sub(Money::from_minor(1, ccy("USD"))),
        Err(MoneyError::Overflow)
    );
    assert_eq!(max_usd.checked_mul(2), Err(MoneyError::Overflow));
    assert_eq!(
        Money::parse("92233720368547758.08", ccy("USD")),
        Err(MoneyError::Overflow)
    );
    assert_eq!(
        Money::parse("-92233720368547758.09", ccy("USD")),
        Err(MoneyError::Overflow)
    );
}

#[test]
fn cross_currency_arithmetic_and_summary_reject_mismatch() {
    let usd = Money::from_minor(100, ccy("USD"));
    let brl = Money::from_minor(100, ccy("BRL"));
    assert_eq!(
        usd.checked_add(brl),
        Err(MoneyError::CurrencyMismatch {
            left: ccy("USD"),
            right: ccy("BRL"),
        })
    );
    assert_eq!(
        usd.checked_sub(brl),
        Err(MoneyError::CurrencyMismatch {
            left: ccy("USD"),
            right: ccy("BRL"),
        })
    );
    assert_eq!(
        Money::checked_sum([usd, brl]),
        Err(MoneyError::CurrencyMismatch {
            left: ccy("USD"),
            right: ccy("BRL"),
        })
    );

    let huge = Money::from_minor(i64::MAX, ccy("USD"));
    let (sum_i128, ccy_res) = Money::checked_sum_i128([huge, huge]).unwrap().unwrap();
    assert_eq!(ccy_res, ccy("USD"));
    assert_eq!(sum_i128, i128::from(i64::MAX) * 2);
    assert_eq!(
        format_summary_i128(sum_i128, ccy("USD"), false, false),
        "$184,467,440,737,095,516.14"
    );
    assert_eq!(Money::checked_sum([huge, huge]), Err(MoneyError::Overflow));
    assert_eq!(Money::checked_sum(std::iter::empty()), Ok(None));
}

#[test]
fn serde_round_trip_preserves_currency_and_minor_units() {
    let original = Money::from_minor(-456_789, ccy("INR"));
    let json = serde_json::to_string(&original).unwrap();
    assert!(json.contains("\"INR\""), "{json}");
    let decoded: Money = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, original);
    assert_eq!(
        parse_minor_units_i128("100000000000000000000.05", 2),
        Ok(10_000_000_000_000_000_000_005)
    );
    assert_eq!(
        format_minor_grouped_i128(-10_000_000_000_000_000_000_005, 2),
        "-100,000,000,000,000,000,000.05"
    );
}

// 声明是进程级的：只用本用例独占的自定义币种码，避免影响并行用例。
#[test]
fn registered_decimals_drive_parse_and_format() {
    let token = ccy("UTSIXDP");
    assert_eq!(token.decimals(), 2);
    token.register_decimals(6);
    token.register_decimals(6);
    assert_eq!(token.decimals(), 6);
    assert_eq!(
        Money::parse("-0.000001", token),
        Ok(Money::from_minor(-1, token))
    );
    assert_eq!(
        Money::from_minor(i64::MIN, token).format_plain(),
        "-9,223,372,036,854.775808"
    );

    let whole = ccy("UTZERODP");
    whole.register_decimals(0);
    assert_eq!(Money::from_minor(-1234, whole).format_plain(), "-1,234");
}

#[test]
#[should_panic(expected = "already registered")]
fn conflicting_decimals_registration_panics() {
    ccy("UTCLASH").register_decimals(6);
    ccy("UTCLASH").register_decimals(8);
}

#[test]
#[should_panic(expected = "exceeds")]
fn oversized_decimals_registration_panics() {
    ccy("UTHUGE").register_decimals(Currency::MAX_DECIMALS + 1);
}

fn any_currency() -> impl Strategy<Value = Currency> {
    prop::sample::select(Currency::builtin().collect::<Vec<_>>())
}

proptest! {
    #[test]
    fn prop_format_parse_round_trip_all_currencies(
        amount in any::<i64>(),
        currency in any_currency(),
    ) {
        let money = Money::from_minor(amount, currency);
        let plain = money.format_plain();
        let ungrouped = money.format_plain_ungrouped();
        prop_assert_eq!(Money::parse(&plain, currency), Ok(money));
        prop_assert_eq!(Money::parse(&ungrouped, currency), Ok(money));
        prop_assert_eq!(
            parse_minor_units_i64(&format_minor_grouped_i64(amount, currency.decimals()), currency.decimals()),
            Ok(amount)
        );
        prop_assert_eq!(
            parse_minor_units_i64(&format_minor_ungrouped_i64(amount, currency.decimals()), currency.decimals()),
            Ok(amount)
        );
    }

    #[test]
    fn prop_checked_add_sub_inverse(
        a in -1_000_000_000_000i64..=1_000_000_000_000i64,
        b in -1_000_000_000_000i64..=1_000_000_000_000i64,
        currency in any_currency(),
    ) {
        let ma = Money::from_minor(a, currency);
        let mb = Money::from_minor(b, currency);
        let sum = ma.checked_add(mb).unwrap();
        prop_assert_eq!(sum.checked_sub(mb), Ok(ma));
        prop_assert_eq!(sum.checked_sub(ma), Ok(mb));
    }

    #[test]
    fn prop_cross_currency_always_rejected(
        a in any::<i64>(),
        b in any::<i64>(),
        c1 in any_currency(),
        c2 in any_currency(),
    ) {
        prop_assume!(c1 != c2);
        let ma = Money::from_minor(a, c1);
        let mb = Money::from_minor(b, c2);
        prop_assert_eq!(
            ma.checked_add(mb),
            Err(MoneyError::CurrencyMismatch { left: c1, right: c2 })
        );
        prop_assert_eq!(
            ma.checked_sub(mb),
            Err(MoneyError::CurrencyMismatch { left: c1, right: c2 })
        );
    }
}
