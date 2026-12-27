mod default;
#[cfg(all(feature = "livecell-fly", feature = "inspect"))]
mod fly_inspect;
#[cfg(all(feature = "livecell-fly", feature = "notify"))]
mod fly_notifications;
#[cfg(all(feature = "livecell-fly", feature = "notify"))]
mod fly_notify_admin;
#[cfg(feature = "livecell-fly")]
mod fly_queue_admin;
#[cfg(feature = "ledger")]
mod ledger_placement;
#[cfg(feature = "livecell")]
mod livecell_mesh;
mod mailbox;
mod node_stat;
#[cfg(feature = "notify")]
mod notify_push;
pub(crate) mod peer_discovery;
mod state;
mod task_adapter;
mod task_control;
mod topology;
pub(crate) mod transport;
mod view;

pub(crate) use default::DefaultAssembly;
pub(crate) use kxed_runtime::event::EventPlugin;
pub(crate) use kxed_runtime::presence::PresencePlugin;

pub(crate) use default::AssemblySettings;
#[cfg(all(feature = "livecell-fly", feature = "inspect"))]
pub(crate) use fly_inspect::FlyInspectPlugin;
#[cfg(all(feature = "livecell-fly", feature = "notify"))]
pub(crate) use fly_notifications::FlyNotificationsPlugin;
#[cfg(all(feature = "livecell-fly", feature = "notify"))]
pub(crate) use fly_notify_admin::FlyNotifyAdminPlugin;
#[cfg(feature = "livecell-fly")]
pub(crate) use fly_queue_admin::FlyQueueAdminPlugin;
#[cfg(feature = "ledger")]
pub(crate) use ledger_placement::installed_ledger_placement;
#[cfg(feature = "livecell")]
pub(crate) use livecell_mesh::installed_livecell_mesh;
pub(crate) use mailbox::MailboxPlugin;
#[cfg(test)]
pub(crate) use mailbox::build_mailbox_router;
#[cfg(feature = "notify")]
pub(crate) use notify_push::installed_user_push;
pub(crate) use state::RuntimeViewState;
pub(crate) use task_adapter::FabricTaskAdapter;
pub(crate) use task_control::FabricTaskControlAdapter;
pub(crate) use topology::{
    check_production_multi_process, configured_process_topology, process_topology,
};
pub use transport::MAX_TCP_FRAME_LEN;
pub(crate) use transport::{TransportPlugin, TransportState};
pub(crate) use view::RuntimeViewPlugin;
