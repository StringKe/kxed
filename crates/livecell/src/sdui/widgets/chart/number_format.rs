//! 图表的数值格式：在这里声明，数据表由服务端写成文本，轴刻度、悬停提示与数据标签由浏览器驱动按同一份参数写成文本。

use super::{ChartKind, ChartWidget};
use crate::sdui::display::{currency_text, format_number};
use kxed_utils::money::Currency;
use serde_json::{Value, json};

/// 浏览器的 `toFixed` 超过 100 位会抛错；`f64` 的有效数字用不到 20 位以上。
const MAX_PRECISION: u8 = 20;

/// 数值写成什么样：千分位数字、百分比或金额。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChartNumberFormat {
    precision: Option<u8>,
    currency: Option<Currency>,
    percent: bool,
    major_units: bool,
    show_code: bool,
}

impl ChartNumberFormat {
    /// 千分位数字，小数位缺省按取值本身的最短表示，与 `Stat::number` 相同。人数这类计数加 `.precision(0)`。
    pub fn number() -> Self {
        Self::default()
    }

    /// 百分比，取值是 0 到 100 的百分数，与 `Stat::meter` 相同：`12.5` 显示 `12.5%`。
    pub fn percent() -> Self {
        Self {
            percent: true,
            ..Self::default()
        }
    }

    /// 金额，符号、负号位置与小数位同 `MoneyColumn`。默认按最小货币单位喂数：USD 的 `123456` 显示 `$1,234.56`。
    pub fn money(currency: Currency) -> Self {
        Self {
            currency: Some(currency),
            ..Self::default()
        }
    }

    value_builders! {
        /// 固定小数位。金额缺省取币种的标准位数。
        precision(precision: u8) => precision = Some(precision.min(MAX_PRECISION));
        /// 金额改按主单位喂数：USD 的 `1234.56` 显示 `$1,234.56`。
        major_units() => major_units = true;
        /// 金额以 ISO 币种代码替代符号，如 `USD 1,234.56`。
        with_code() => show_code = true;
    }

    fn fixed(&self) -> Option<u8> {
        self.precision
            .or_else(|| self.currency.map(|currency| currency.decimals()))
    }

    /// 取值要除以 10 的几次方才是显示的单位。
    fn shift(&self) -> u8 {
        match self.currency {
            Some(currency) if !self.major_units => currency.decimals(),
            _ => 0,
        }
    }

    fn affixes(&self) -> (String, String) {
        let Some(currency) = self.currency else {
            let suffix = if self.percent { "%" } else { "" };
            return (String::new(), suffix.to_string());
        };
        let (code, symbol) = (currency.code(), currency.symbol());
        if !self.show_code && currency.is_symbol_suffix() {
            (String::new(), format!(" {symbol}"))
        } else if self.show_code || symbol == code {
            (format!("{code} "), String::new())
        } else {
            (symbol.to_string(), String::new())
        }
    }

    pub(super) fn text(&self, value: f64) -> String {
        let shown = value / 10f64.powi(i32::from(self.shift()));
        let (prefix, suffix) = self.affixes();
        let number = format_number(shown, self.fixed(), ",", ".");
        currency_text(&number, &prefix) + &suffix
    }

    fn to_json(self) -> Value {
        let (prefix, suffix) = self.affixes();
        json!({ "precision": self.fixed(), "shift": self.shift(), "prefix": prefix, "suffix": suffix })
    }
}

/// 一条序列的格式，以及取值是数组时哪一位才是数值。
pub(super) type SeriesFormat = (ChartNumberFormat, usize);

/// 序列可以写成单个对象，也可以是数组。
pub(super) fn series_list(option: &Value) -> Vec<&Value> {
    match &option["series"] {
        Value::Array(list) => list.iter().collect(),
        other => vec![other],
    }
}

/// 序列的数值落在哪条轴上：轴名、第几条、数值在 `[x, y]` 里的位置。类目写在 y 轴的是横向图，数值走 x 轴。
fn value_axis(option: &Value, series: &Value) -> (&'static str, usize, usize) {
    let index = |key: &str| {
        let raw = series[key].as_u64().unwrap_or(0);
        usize::try_from(raw).unwrap_or(0)
    };
    let y = index("yAxisIndex");
    let axis = option["yAxis"].get(y).unwrap_or(&option["yAxis"]);
    let horizontal = match axis["type"].as_str() {
        Some(kind) => kind == "category",
        None => axis["data"].is_array(),
    };
    if horizontal {
        ("xAxis", index("xAxisIndex"), 0)
    } else {
        ("yAxis", y, 1)
    }
}

/// 从补丁后的最终选项算出每条序列用哪个格式，以及交给浏览器驱动的参数；没有声明格式时参数为 `None`。
pub(super) fn resolve(
    chart: &ChartWidget,
    option: &Value,
) -> (Vec<Option<SeriesFormat>>, Option<Value>) {
    let mut axes = Vec::new();
    let formats: Vec<Option<SeriesFormat>> = series_list(option)
        .into_iter()
        .map(|series| {
            if series["type"] == ChartKind::Heatmap.slug() {
                return chart.number_format.map(|format| (format, 2));
            }
            let (axis, index, at) = value_axis(option, series);
            let own = chart.axis_number_formats.get(&index).copied();
            let format = own.or(chart.number_format)?;
            if !option[axis].is_null() {
                axes.push(json!({ "axis": axis, "index": index, "format": format.to_json() }));
            }
            Some((format, at))
        })
        .collect();
    let series: Vec<Value> = formats
        .iter()
        .map(|format| {
            format.map_or(
                Value::Null,
                |(format, at)| json!({ "format": format.to_json(), "at": at }),
            )
        })
        .collect();
    let meta = formats
        .iter()
        .any(Option::is_some)
        .then(|| json!({ "series": series, "axes": axes }));
    (formats, meta)
}
