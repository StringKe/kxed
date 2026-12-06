//! `money` 模块单元测试与 proptest：覆盖多币种解析/格式化往返、防精度丢失、跨币种拒算与溢出保护。

use super::{
    format_minor_grouped_i128, format_minor_grouped_i64, format_minor_ungrouped_i64,
    format_summary_i128, parse_minor_units_i128, parse_minor_units_i64, Currency, Money,
    MoneyError,
};
use proptest::prelude::*;

#[test]
fn currency_lookup_and_metadata_cover_all_builtin_currencies() {
    for currency in Currency::ALL {
        let code = currency.code();
        assert_eq!(Currency::from_code(code), Ok(currency));
        assert_eq!(
            Currency::from_code(&format!("  {}  ", code.to_lowercase())),
            Ok(currency)
        );
        assert!(!currency.symbol().is_empty());
        assert!(matches!(currency.decimals(), 0 | 2));
    }
    assert_eq!(Currency::JPY.decimals(), 0);
    assert_eq!(Currency::KRW.decimals(), 0);
    assert_eq!(Currency::VND.decimals(), 0);
    assert_eq!(Currency::USD.decimals(), 2);
    assert_eq!(Currency::BRL.decimals(), 2);
    assert_eq!(Currency::INR.decimals(), 2);
    assert_eq!(Currency::USDT.decimals(), 2);
    assert!(Currency::USDT.is_symbol_suffix());
    assert!(!Currency::USD.is_symbol_suffix());
    assert_eq!(
        Currency::from_code("XYZ"),
        Err(MoneyError::UnknownCurrency {
            code: "XYZ".to_owned()
        })
    );
}

#[test]
fn parse_and_format_exact_without_float_precision_loss() {
    let usd = Money::parse("0.10", Currency::USD)
        .unwrap()
        .checked_add(Money::parse("0.20", Currency::USD).unwrap())
        .unwrap();
    assert_eq!(usd.amount(), 30);
    assert_eq!(usd.format_plain(), "0.30");
    assert_eq!(usd.format_with_symbol(), "$0.30");
    assert_eq!(usd.format_signed(), "+$0.30");

    let large = Money::parse("90,071,992,547,409.93", Currency::USD).unwrap();
    assert_eq!(large.amount(), 9_007_199_254_740_993);
    assert_eq!(large.format_plain(), "90,071,992,547,409.93");
    assert_eq!(large.format_plain_ungrouped(), "90071992547409.93");

    let brl = Money::parse("-1,234.5", Currency::BRL).unwrap();
    assert_eq!(brl.amount(), -123_450);
    assert_eq!(brl.format_with_symbol(), "-R$1,234.50");
    assert_eq!(brl.format_with_code(), "-BRL 1,234.50");
    assert_eq!(brl.format_signed(), "-R$1,234.50");

    let jpy = Money::parse("+1,500", Currency::JPY).unwrap();
    assert_eq!(jpy.amount(), 1_500);
    assert_eq!(jpy.format_with_symbol(), "¥1,500");
    assert_eq!(jpy.format_signed(), "+¥1,500");

    let usdt = Money::parse("2500.75", Currency::USDT).unwrap();
    assert_eq!(usdt.format_with_symbol(), "2,500.75 USDT");
    assert_eq!(usdt.format_signed(), "+2,500.75 USDT");

    let neg_zero = Money::parse("-0.00", Currency::USD).unwrap();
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
            Money::parse(invalid, Currency::USD),
            Err(MoneyError::InvalidFormat),
            "input should fail: {invalid:?}"
        );
    }

    assert_eq!(
        Money::parse("12.345", Currency::USD),
        Err(MoneyError::TooManyDecimalPlaces { max: 2, actual: 3 })
    );
    assert_eq!(
        Money::parse("100.5", Currency::JPY),
        Err(MoneyError::TooManyDecimalPlaces { max: 0, actual: 1 })
    );
}

#[test]
fn i64_min_and_max_boundaries_and_overflow_protection() {
    let min_usd = Money::from_minor(i64::MIN, Currency::USD);
    let min_plain = min_usd.format_plain();
    assert_eq!(min_plain, "-92,233,720,368,547,758.08");
    assert_eq!(Money::parse(&min_plain, Currency::USD), Ok(min_usd));
    assert_eq!(min_usd.checked_neg(), Err(MoneyError::Overflow));
    assert_eq!(min_usd.checked_abs(), Err(MoneyError::Overflow));

    let max_usd = Money::from_minor(i64::MAX, Currency::USD);
    let max_plain = max_usd.format_plain();
    assert_eq!(max_plain, "92,233,720,368,547,758.07");
    assert_eq!(Money::parse(&max_plain, Currency::USD), Ok(max_usd));
    assert_eq!(
        max_usd.checked_add(Money::from_minor(1, Currency::USD)),
        Err(MoneyError::Overflow)
    );
    assert_eq!(
        min_usd.checked_sub(Money::from_minor(1, Currency::USD)),
        Err(MoneyError::Overflow)
    );
    assert_eq!(max_usd.checked_mul(2), Err(MoneyError::Overflow));
    assert_eq!(
        Money::parse("92233720368547758.08", Currency::USD),
        Err(MoneyError::Overflow)
    );
    assert_eq!(
        Money::parse("-92233720368547758.09", Currency::USD),
        Err(MoneyError::Overflow)
    );
}

#[test]
fn cross_currency_arithmetic_and_summary_reject_mismatch() {
    let usd = Money::from_minor(100, Currency::USD);
    let brl = Money::from_minor(100, Currency::BRL);
    assert_eq!(
        usd.checked_add(brl),
        Err(MoneyError::CurrencyMismatch {
            left: Currency::USD,
            right: Currency::BRL,
        })
    );
    assert_eq!(
        usd.checked_sub(brl),
        Err(MoneyError::CurrencyMismatch {
            left: Currency::USD,
            right: Currency::BRL,
        })
    );
    assert_eq!(
        Money::checked_sum([usd, brl]),
        Err(MoneyError::CurrencyMismatch {
            left: Currency::USD,
            right: Currency::BRL,
        })
    );

    let huge = Money::from_minor(i64::MAX, Currency::USD);
    let (sum_i128, ccy) = Money::checked_sum_i128([huge, huge]).unwrap().unwrap();
    assert_eq!(ccy, Currency::USD);
    assert_eq!(sum_i128, i128::from(i64::MAX) * 2);
    assert_eq!(
        format_summary_i128(sum_i128, Currency::USD, false, false),
        "$184,467,440,737,095,516.14"
    );
    assert_eq!(
        Money::checked_sum([huge, huge]),
        Err(MoneyError::Overflow)
    );
    assert_eq!(Money::checked_sum(std::iter::empty()), Ok(None));
}

#[test]
fn serde_round_trip_preserves_currency_and_minor_units() {
    let original = Money::from_minor(-456_789, Currency::INR);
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

fn any_currency() -> impl Strategy<Value = Currency> {
    prop::sample::select(Currency::ALL.to_vec())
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
