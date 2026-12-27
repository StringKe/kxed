//! 月历排版需要的公历算术：闰年、月长、星期与月份平移，全部是整数运算。
//! 只有「今天」要按查看者时区取当天，这一处用 jiff。

/// 不含时刻与时区的公历日期。它只服务月历排版，不是字段值的类型：字段值仍是裸字符串。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct CivilDate {
    pub(super) year: i32,
    pub(super) month: u32,
    pub(super) day: u32,
}

impl CivilDate {
    /// 解析 `YYYY-MM-DD`，允许 `T` 或空格后跟时刻段。日期不合法时返回 `None`，因此被篡改的 store 值不会渲染出越界的日格。
    pub(super) fn parse(text: &str) -> Option<Self> {
        let date = text.split(['T', ' ']).next()?;
        let mut parts = date.split('-');
        let year = parts.next()?.parse().ok()?;
        let month = parts.next()?.parse().ok()?;
        let day = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Self::new(year, month, day)
    }

    pub(super) fn new(year: i32, month: u32, day: u32) -> Option<Self> {
        let valid = (1..=9999).contains(&year)
            && (1..=12).contains(&month)
            && day >= 1
            && day <= days_in_month(year, month);
        valid.then_some(Self { year, month, day })
    }

    pub(super) fn iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    pub(super) fn is_weekend(self) -> bool {
        matches!(self.weekday(), 0 | 6)
    }

    pub(super) fn shift_days(self, delta: i64) -> Self {
        from_epoch_days(self.to_epoch_days() + delta)
    }

    /// Howard Hinnant 的 days_from_civil：公历日期转为自 1970-01-01 起的天数。
    fn to_epoch_days(self) -> i64 {
        let year = i64::from(self.year) - i64::from(self.month <= 2);
        let era = year.div_euclid(400);
        let yoe = year - era * 400;
        let month = i64::from(self.month);
        let doy =
            (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(self.day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// 星期几，0 表示周日。Sakamoto 算法只对公元后年份成立，`new` 已把年份限制在 1..=9999。
    pub(super) fn weekday(self) -> u32 {
        const SHIFT: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
        let year = if self.month < 3 {
            self.year - 1
        } else {
            self.year
        };
        let index = year + year / 4 - year / 100
            + year / 400
            + SHIFT[(self.month - 1) as usize]
            + self.day as i32;
        index.rem_euclid(7) as u32
    }
}

/// 月历当前显示的年月。翻月只在这个类型上做加减，日期本身不参与。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CivilMonth {
    pub(super) year: i32,
    pub(super) month: u32,
}

impl CivilMonth {
    /// 解析 `YYYY-MM`，多余的日与时刻段会被忽略，因此完整日期字符串也能直接落月。
    pub(super) fn parse(text: &str) -> Option<Self> {
        let head = text.split(['T', ' ']).next()?;
        let mut parts = head.split('-');
        let year = parts.next()?.parse().ok()?;
        let month = parts.next()?.parse().ok()?;
        Self::new(year, month)
    }

    pub(super) fn new(year: i32, month: u32) -> Option<Self> {
        let valid = (1..=9999).contains(&year) && (1..=12).contains(&month);
        valid.then_some(Self { year, month })
    }

    pub(super) fn of(date: CivilDate) -> Self {
        Self {
            year: date.year,
            month: date.month,
        }
    }

    pub(super) fn length(self) -> u32 {
        days_in_month(self.year, self.month)
    }

    pub(super) fn day(self, day: u32) -> Option<CivilDate> {
        CivilDate::new(self.year, self.month, day)
    }

    /// 自公元 0 年 1 月起的月序号，翻月的 `$field.next` / `$field.prev` 在它上面加减。
    /// 按周排版的整月格子，首尾用相邻月份的日期补满整周；超出 1..=9999 年的格子为 `None`。
    /// `first_column` 是首列的星期，0 表示周日。
    pub(super) fn grid(self, first_column: u32) -> Vec<Option<CivilDate>> {
        let Some(first) = self.day(1) else {
            return Vec::new();
        };
        let lead = (first.weekday() + 7 - first_column) % 7;
        let cells = (lead + self.length()).div_ceil(7) * 7;
        (0..cells)
            .map(|cell| {
                let date = first.shift_days(i64::from(cell) - i64::from(lead));
                (1..=9999).contains(&date.year).then_some(date)
            })
            .collect()
    }

    pub(super) fn ordinal(self) -> i64 {
        i64::from(self.year) * 12 + i64::from(self.month) - 1
    }

    pub(super) fn from_ordinal(ordinal: i64) -> Self {
        let ordinal = ordinal.clamp(12, 9999 * 12 + 11);
        Self {
            year: ordinal.div_euclid(12) as i32,
            month: ordinal.rem_euclid(12) as u32 + 1,
        }
    }
}

pub(super) fn is_leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

pub(super) fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// 查看者时区里的今天。面板之外没有查看者时区，先按 UTC 取，浏览器再按本地时区改标（`data-kxed-today-zone` 缺席）。
pub(super) fn today() -> CivilDate {
    let zone = today_zone()
        .and_then(|name| jiff::tz::TimeZoneDatabase::bundled().get(&name).ok())
        .unwrap_or(jiff::tz::TimeZone::UTC);
    let date = zone.to_datetime(jiff::Timestamp::now()).date();
    CivilDate {
        year: i32::from(date.year()),
        month: date.month().unsigned_abs().into(),
        day: date.day().unsigned_abs().into(),
    }
}

/// 写进日历面板的 `data-kxed-today-zone`：只取页面上下文显式设置的查看者时区，缺席时浏览器按本地时区算。
pub(super) fn today_zone() -> Option<String> {
    #[cfg(feature = "fly")]
    {
        crate::fly::panel::ViewerTimezone::scoped().map(|tz| tz.as_str().to_owned())
    }
    #[cfg(not(feature = "fly"))]
    {
        None
    }
}

/// Howard Hinnant 的 civil_from_days：把 1970-01-01 起的天数还原成公历日期。
fn from_epoch_days(days: i64) -> CivilDate {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    CivilDate {
        year: (year_of_era + era * 400 + i64::from(month <= 2)) as i32,
        month: month as u32,
        day: day as u32,
    }
}
