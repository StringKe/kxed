//! 沙箱里的 `Intl`：在 `llrt_intl` 的 `DateTimeFormat` 之上补 `NumberFormat`、`PluralRules` 与 `getCanonicalLocales`，数据与服务端 `kxed-i18n` 同源。

use kxed_i18n::{DateLength, I18n, I18nError, Locale, NumberOptions, PluralKind};
use rquickjs::object::{Accessor, Property};
use rquickjs::prelude::Func;
use rquickjs::{Ctx, Exception, Function, Object, Result, Value};

const SOURCE: &str = include_str!("intl.js");

const MEMBERS: [&str; 4] = [
    "DateTimeFormat",
    "getCanonicalLocales",
    "NumberFormat",
    "PluralRules",
];

/// 每次渲染都是新的 Context，多数页面用不到 `Intl`：先只挂访问器，第一次读取时才执行 [`SOURCE`]。
pub(super) fn install_intl<'js>(ctx: &Ctx<'js>) -> Result<()> {
    kxed_llrt::llrt_intl::init(ctx)?;
    let globals = ctx.globals();
    let intl = Object::new(ctx.clone())?;
    intl.set_prototype(Some(&globals.get::<_, Object>("Intl")?))?;
    for name in MEMBERS {
        intl.prop(
            name,
            Accessor::new(
                move |ctx: Ctx<'js>| member(ctx, name),
                move |ctx: Ctx<'js>, value: Value<'js>| replace(ctx, name, value),
            )
            .configurable(),
        )?;
    }
    globals.set("Intl", intl)
}

fn member<'js>(ctx: Ctx<'js>, name: &'static str) -> Result<Value<'js>> {
    define_members(&ctx)?;
    ctx.globals().get::<_, Object>("Intl")?.get(name)
}

fn replace<'js>(ctx: Ctx<'js>, name: &'static str, value: Value<'js>) -> Result<()> {
    let intl: Object = ctx.globals().get("Intl")?;
    intl.prop(name, Property::from(value).writable().configurable())
}

fn define_members(ctx: &Ctx<'_>) -> Result<()> {
    let native = Object::new(ctx.clone())?;
    native.set(
        "canonical",
        Func::from(|tag: String| {
            Locale::parse(&tag)
                .ok()
                .map(|locale| locale.as_str().to_owned())
        }),
    )?;
    native.set("number", Func::from(number))?;
    native.set("currency", Func::from(currency))?;
    native.set("plural", Func::from(plural))?;
    native.set("date", Func::from(date))?;
    ctx.eval::<Function, _>(SOURCE)?.call::<_, ()>((native,))
}

fn number(
    ctx: Ctx<'_>,
    tag: String,
    value: f64,
    min: u8,
    max: u8,
    grouping: bool,
    latin_digits: bool,
) -> Result<String> {
    let locale = locale(&ctx, &tag)?;
    Ok(I18n::format_number_with(
        &locale,
        value,
        NumberOptions {
            grouping,
            latin_digits,
            ..fraction(min, max)
        },
    ))
}

fn currency(
    ctx: Ctx<'_>,
    tag: String,
    value: f64,
    code: String,
    latin_digits: bool,
) -> Result<String> {
    I18n::format_currency_with(&locale(&ctx, &tag)?, value, &code, latin_digits)
        .map_err(|err| range(&ctx, &err))
}

fn plural(
    ctx: Ctx<'_>,
    tag: String,
    value: f64,
    min: u8,
    max: u8,
    ordinal: bool,
) -> Result<&'static str> {
    let kind = if ordinal {
        PluralKind::Ordinal
    } else {
        PluralKind::Cardinal
    };
    let locale = locale(&ctx, &tag)?;
    Ok(I18n::plural_category(
        &locale,
        value,
        kind,
        fraction(min, max),
    ))
}

fn date(
    ctx: Ctx<'_>,
    tag: String,
    iso: String,
    style: String,
    latin_digits: bool,
) -> Result<String> {
    let length = match style.as_str() {
        "short" => DateLength::Short,
        "long" => DateLength::Long,
        _ => DateLength::Medium,
    };
    I18n::format_date_with(&locale(&ctx, &tag)?, &iso, length, latin_digits)
        .map_err(|err| range(&ctx, &err))
}

fn fraction(min: u8, max: u8) -> NumberOptions {
    NumberOptions {
        min_fraction_digits: Some(min),
        max_fraction_digits: Some(max),
        ..NumberOptions::default()
    }
}

fn locale(ctx: &Ctx<'_>, tag: &str) -> Result<Locale> {
    Locale::parse(tag).map_err(|err| range(ctx, &err))
}

fn range(ctx: &Ctx<'_>, err: &I18nError) -> rquickjs::Error {
    Exception::throw_range(ctx, &err.to_string())
}
