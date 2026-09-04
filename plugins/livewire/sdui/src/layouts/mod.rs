mod containers;
mod group;
mod tabs;
#[cfg(test)]
mod tests;
mod wizard;

pub use containers::{Fieldset, Grid, Section};
pub use group::Group;
pub use tabs::{Tab, Tabs};
pub use wizard::{Step, Wizard};

macro_rules! schema_layout {
    ($($layout:ty),+ $(,)?) => {$(
        impl crate::schema::SchemaComponent for $layout {
            fn render_schema(&self, context: &crate::ClosureCtx<'_>) -> crate::Html {
                self.render_with_context(context)
            }
        }
    )+};
}

schema_layout!(Fieldset, Grid, Group, Section, Tabs, Wizard);
