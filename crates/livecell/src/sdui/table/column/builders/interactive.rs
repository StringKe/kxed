//! 文本装饰、交互链接与可编辑列的 builder 宏，拆出以保持单文件简洁。

/// 文本装饰 builder：截断、前后缀与复制按钮。要求类型有一个名为 `column` 的成员。
#[macro_export]
macro_rules! column_text_builders {
    () => {
        /// 超过指定 char 数后截断并补省略号，`<td>` 同时带上全文的 title。
        pub fn limit(mut self, characters: usize) -> Self {
            self.column.limit = Some(characters);
            self
        }
        /// 超过指定词数后截断并补省略号，先于 `limit` 生效。
        pub fn words(mut self, words: usize) -> Self {
            self.column.words = Some(words);
            self
        }
        /// 展示文本前面的固定内容，截断之后才拼上，因此不会被截掉。
        pub fn prefix(mut self, prefix: impl $crate::sdui::IntoClosure<String>) -> Self {
            self.column.prefix = Some(prefix.into_closure());
            self
        }
        pub fn suffix(mut self, suffix: impl $crate::sdui::IntoClosure<String>) -> Self {
            self.column.suffix = Some(suffix.into_closure());
            self
        }
        /// 取值旁边放一个复制按钮，复制的是记录原文而不是格式化后的展示文本。
        pub fn copyable(mut self) -> Self {
            self.column.copyable = $crate::sdui::Closure::value(true);
            self
        }
        pub fn copyable_if(mut self, copyable: impl $crate::sdui::IntoClosure<bool>) -> Self {
            self.column.copyable = copyable.into_closure();
            self
        }
        pub fn copy_label(mut self, label: impl $crate::sdui::IntoClosure<String>) -> Self {
            self.column.copy_label = label.into_closure();
            self
        }
    };
}

/// 为展示型列生成 `url`、快捷筛选与单元格动作 builder。可编辑列不用它，因为控件套在链接或按钮里点不出编辑。
#[macro_export]
macro_rules! column_link_builders {
    ($type:ty) => {
        impl $type {
            pub fn url(mut self, url: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.column.url = Some(url.into_closure());
                self
            }
            pub fn open_in_new_tab(mut self) -> Self {
                self.column.open_in_new_tab = true;
                self
            }
            /// 声明 `url` 目标页的骨架形状，点击后先显示它再等服务端回应。
            pub fn skeleton(mut self, skeleton: $crate::sdui::RouteSkeleton) -> Self {
                self.column.skeleton = Some(skeleton);
                self
            }
            /// 点击单元格按本列名筛选并回到第一页。
            pub fn quick_filter(self) -> Self {
                let name = self.column.name.clone();
                self.filter_link(name)
            }
            /// 点击单元格按指定筛选键筛选并回到第一页。
            pub fn filter_link(mut self, key: impl Into<String>) -> Self {
                self.column.filter_key = Some(key.into());
                self.column.record_link = false;
                self.column.assets = std::mem::take(&mut self.column.assets)
                    .styles([$crate::sdui::table::column::column_style()]);
                self
            }
            /// 点击单元格按指定筛选键与自定义闭包取值筛选并回到第一页。
            pub fn filter_link_value(
                mut self,
                key: impl Into<String>,
                value: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.column.filter_key = Some(key.into());
                self.column.filter_value = Some(value.into_closure());
                self.column.record_link = false;
                self.column.assets = std::mem::take(&mut self.column.assets)
                    .styles([$crate::sdui::table::column::column_style()]);
                self
            }
            /// 点击单元格触发一次 wire 动作（无显式 `url` 时生效），默认参数为当前行 key。
            pub fn action(mut self, action: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.column.cell_action = Some(action.into_closure());
                self.column.record_link = false;
                self
            }
            /// 单元格点击动作的参数，求值根为整条记录。
            pub fn action_arguments(
                mut self,
                arguments: impl $crate::sdui::IntoClosure<Vec<$crate::sdui::Value>>,
            ) -> Self {
                self.column.cell_action_arguments = Some(arguments.into_closure());
                self.column.record_link = false;
                self
            }
        }
    };
}

/// 为持有 `edit: ColumnEdit` 的可编辑列生成禁用、debounce 与关联动作/procedure builder。
#[macro_export]
macro_rules! column_edit_builders {
    ($type:ty) => {
        impl $type {
            pub fn disabled(mut self) -> Self {
                self.edit.disabled = $crate::sdui::Closure::value(true);
                self
            }
            pub fn disabled_if(mut self, disabled: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.edit.disabled = disabled.into_closure();
                self
            }
            pub fn debounce(mut self, delay: ::std::time::Duration) -> Self {
                self.edit.debounce = delay;
                self
            }
            pub fn inline_action(mut self, action: impl Into<String>) -> Self {
                self.edit.inline_action = Some(action.into());
                self
            }
            /// 登记行内写操作 procedure，供页面能力探测收集。
            pub fn run(mut self, procedure: impl Into<&'static str>) -> Self {
                let procedure = procedure.into();
                $crate::sdui::record_procedure_use(procedure, $crate::sdui::ProcedureUsage::Write);
                self.edit.procedure = Some(procedure);
                self
            }
        }
    };
}
