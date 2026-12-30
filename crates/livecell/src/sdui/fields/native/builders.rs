//! 日期时间字段的链式 builder。三个类型的声明面完全一致，因此用一个宏生成，避免同一组 setter 抄三遍后各自漂移。

/// 生成时间字段的共享 builder。要求类型有名为 `temporal` 的 `Temporal` 成员。
macro_rules! temporal_builders {
    ($type:ty) => {
        impl $type {
            pub fn value(mut self, value: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.temporal.value = value.into_closure();
                self
            }

            /// 可选取值下界。原生模式写进 input 的 min，月历模式用来禁用越界日格。
            pub fn min(mut self, min: impl $crate::sdui::IntoClosure<String>) -> Self {
                let min = min.into_closure();
                self.field
                    .set_constraint($crate::sdui::schema::field::FieldConstraint::DateMin(
                        min.clone(),
                    ));
                self.temporal.min = Some(min);
                self
            }

            pub fn max(mut self, max: impl $crate::sdui::IntoClosure<String>) -> Self {
                let max = max.into_closure();
                self.field
                    .set_constraint($crate::sdui::schema::field::FieldConstraint::DateMax(
                        max.clone(),
                    ));
                self.temporal.max = Some(max);
                self
            }

            /// 原生 input 的 step。日期按天、时间按秒计，月历模式不写这个属性。
            pub fn step(mut self, step: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.temporal.step = Some(step.into_closure());
                self
            }

            pub fn clearable(self) -> Self {
                self.clearable_if(true)
            }

            /// 有值且可编辑时渲染清空按钮，点击以 `$field.select` 把字段写成空串。
            pub fn clearable_if(mut self, clearable: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.temporal.clearable = clearable.into_closure();
                self
            }

            pub fn clear_label(mut self, label: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.temporal.clear_label = label.into_closure();
                self
            }

            /// 候选值列表，渲染成自定义面板顶部的快捷选项芯片。
            pub fn datalist(
                mut self,
                options: impl $crate::sdui::IntoClosure<Vec<String>>,
            ) -> Self {
                self.temporal.datalist = Some(options.into_closure());
                self
            }

            /// 调用没有效果：日期与日期时间字段总是走自定义月历面板。
            pub fn calendar(self) -> Self {
                self.calendar_if(true)
            }

            pub fn calendar_if(self, calendar: impl $crate::sdui::IntoClosure<bool>) -> Self {
                let _ = calendar.into_closure();
                self
            }

            /// 每周第一列是星期几，1 是周一、7 是周日，越界值会被夹到这个区间。
            pub fn first_day_of_week(mut self, day: impl $crate::sdui::IntoClosure<u8>) -> Self {
                self.temporal.calendar.first_day_of_week = day.into_closure();
                self
            }

            /// 不可选中的日期，元素是 `YYYY-MM-DD`。命中的日格渲染成 disabled 按钮。
            pub fn disabled_dates(
                mut self,
                dates: impl $crate::sdui::IntoClosure<Vec<String>>,
            ) -> Self {
                let dates = dates.into_closure();
                self.field.set_constraint(
                    $crate::sdui::schema::field::FieldConstraint::DisabledDates(dates.clone()),
                );
                self.temporal.calendar.disabled_dates = dates;
                self
            }

            /// 点选日期后关闭浮层。`DatePicker` 缺省开启，`DateTimePicker` 缺省关闭。
            pub fn close_on_date_selection(self) -> Self {
                self.close_on_date_selection_if(true)
            }

            pub fn close_on_date_selection_if(
                mut self,
                close: impl $crate::sdui::IntoClosure<bool>,
            ) -> Self {
                self.temporal.calendar.close_on_date_selection = Some(close.into_closure());
                self
            }

            /// 字段没有值时月历默认落在哪个月。不声明时退回 UTC 当天所在月。
            pub fn default_focused_date(
                mut self,
                date: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.temporal.calendar.default_focused_date = Some(date.into_closure());
                self
            }

            /// 十二个月份的显示名，顺序从一月起。长度不是 12 时退回按 page 语言取的内置月份名。
            pub fn month_labels(
                mut self,
                labels: impl $crate::sdui::IntoClosure<Vec<String>>,
            ) -> Self {
                self.temporal.calendar.month_labels = Some(labels.into_closure());
                self
            }

            /// 七个星期的显示名，顺序从周日起，实际列序由 `first_day_of_week` 决定。
            pub fn weekday_labels(
                mut self,
                labels: impl $crate::sdui::IntoClosure<Vec<String>>,
            ) -> Self {
                self.temporal.calendar.weekday_labels = labels.into_closure();
                self
            }

            pub fn previous_month_label(
                mut self,
                label: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.temporal.calendar.previous_label = label.into_closure();
                self
            }

            pub fn next_month_label(
                mut self,
                label: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.temporal.calendar.next_label = label.into_closure();
                self
            }

            /// 日面板标题按钮的提示，点击后切到月面板。
            pub fn month_view_label(
                mut self,
                label: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.temporal.calendar.month_view_label = label.into_closure();
                self
            }

            /// 月面板标题按钮的提示，点击后切到年面板。
            pub fn year_view_label(
                mut self,
                label: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.temporal.calendar.year_view_label = label.into_closure();
                self
            }

            pub fn previous_year_label(
                mut self,
                label: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.temporal.calendar.previous_year_label = label.into_closure();
                self
            }

            pub fn next_year_label(
                mut self,
                label: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.temporal.calendar.next_year_label = label.into_closure();
                self
            }

            pub fn previous_decade_label(
                mut self,
                label: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.temporal.calendar.previous_decade_label = label.into_closure();
                self
            }

            pub fn next_decade_label(
                mut self,
                label: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.temporal.calendar.next_decade_label = label.into_closure();
                self
            }
        }
    };
}

/// 生成秒精度开关。只有带时刻的字段才有意义：日期字段的 step 单位是天。
macro_rules! temporal_seconds_builders {
    ($type:ty) => {
        impl $type {
            /// 去掉秒精度，等价于 step=60。
            pub fn without_seconds(self) -> Self {
                self.step("60")
            }

            /// 打开秒精度，等价于 step=1。
            pub fn with_seconds(self) -> Self {
                self.step("1")
            }
        }
    };
}

pub(super) use {temporal_builders, temporal_seconds_builders};
