//! Serves this Agent over the app-server protocol, so another application —
//! the `remote` row of another installation included — can drive it.
//!
//! The server owns a [`AgentApplicationService`] and nothing else: it
//! registers the sessions its client created, forwards every event they
//! produce as `session.event`, and answers the client's calls with the
//! service's own methods. An approval or a question is a request *to* the
//! client; a client that did not say it answers them is never
//! asked, and the approval is refused, so an unanswering client narrows what
//! the Agent does rather than widening it.
//!
//! Frames arrive over a carrier ([`transport`]); the server knows nothing
//! about which one, and a carrier knows nothing about what a frame means.

mod management;
pub use management::{provider_registry_view, ManagementAction, ProviderRegistry};
mod maintenance;
pub use maintenance::ServerMaintenance;
mod background;
pub mod dispatch;
mod routes;
mod shutdown;
mod sink;
mod threads;
pub use threads::ThreadServer;
pub mod transport;

pub use background::ServerBackground;
pub use dispatch::{AppServer, AppServerOptions};
pub use routes::Routes;
pub use shutdown::ShutdownSignal;
pub use sink::EventForwarder;
