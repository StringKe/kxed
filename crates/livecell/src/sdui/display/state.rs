use crate::sdui::schema::{Closure, Color};

#[derive(Default)]
pub(crate) struct StateDisplay {
    pub label: Option<Closure<String>>,
    pub color: Option<Color>,
}

macro_rules! state_builders {
    () => {
        /// 为指定取值登记展示文案；同一取值重复登记时后者覆盖前者。
        pub fn label_for(
            mut self,
            value: impl Into<String>,
            label: impl IntoClosure<String>,
        ) -> Self {
            self.states.entry(value.into()).or_default().label = Some(label.into_closure());
            self
        }

        /// 批量登记取值到展示文案的映射。
        pub fn labels<S, L>(mut self, labels: impl IntoIterator<Item = (S, L)>) -> Self
        where
            S: Into<String>,
            L: IntoClosure<String>,
        {
            for (value, label) in labels {
                self = self.label_for(value, label);
            }
            self
        }

        /// 为指定取值登记语义色徽章；同一取值重复登记时后者覆盖前者。
        pub fn color_for(mut self, value: impl Into<String>, color: Color) -> Self {
            self.states.entry(value.into()).or_default().color = Some(color);
            self
        }

        /// 批量登记取值到语义色徽章的映射。
        pub fn colors<S>(mut self, colors: impl IntoIterator<Item = (S, Color)>) -> Self
        where
            S: Into<String>,
        {
            for (value, color) in colors {
                self = self.color_for(value, color);
            }
            self
        }

        /// 登记状态值对应的展示文案与语义色。重复登记以最后一次为准。
        pub fn state(
            mut self,
            value: impl Into<String>,
            label: impl IntoClosure<String>,
            color: Color,
        ) -> Self {
            self.states.insert(
                value.into(),
                StateDisplay {
                    label: Some(label.into_closure()),
                    color: Some(color),
                },
            );
            self
        }

        /// 批量登记状态值对应的展示文案与语义色。
        pub fn states<S, L>(mut self, states: impl IntoIterator<Item = (S, L, Color)>) -> Self
        where
            S: Into<String>,
            L: IntoClosure<String>,
        {
            for (value, label, color) in states {
                self = self.state(value, label, color);
            }
            self
        }
    };
}

pub(crate) use state_builders;
