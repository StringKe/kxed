mod composed_workbench;
mod multi_form_recovery;
mod query_link;
mod refresh;
mod settings_form;
mod tabbed_board;
mod unhandled_action;
mod workbench;
mod workbench_reactivity;
mod workbench_routing;

use crate::fly::panel::{Panel, PanelAccess};
use crate::sdui::Viewer;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct OpenPanel(pub(super) AtomicBool);

impl OpenPanel {
    pub(super) fn allowed() -> Arc<Self> {
        Arc::new(Self(AtomicBool::new(true)))
    }
}

impl PanelAccess for OpenPanel {
    async fn allows(&self, _panel: &str, _viewer: &Viewer, _path: &str) -> Result<bool, String> {
        Ok(self.0.load(Ordering::SeqCst))
    }
}

pub(super) fn admin_panel() -> Panel {
    Panel::new("admin", "/admin", OpenPanel::allowed())
}
