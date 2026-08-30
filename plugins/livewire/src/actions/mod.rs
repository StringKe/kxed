mod action;
mod button;
mod link;
mod modal;
#[cfg(test)]
mod tests;

pub use action::Action;
pub use button::Button;
pub use link::Link;
pub use modal::Modal;

macro_rules! schema_action {
    ($($action:ty),+ $(,)?) => {$(
        impl crate::schema::SchemaComponent for $action {
            fn render_schema(&self, context: &crate::ClosureCtx<'_>) -> crate::Html {
                self.render_with_context(context)
            }
        }
    )+};
}

schema_action!(Action, Button, Link);
