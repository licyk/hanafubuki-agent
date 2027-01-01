//! v2 local HTTP/WS extension runtime: launch preparation, Python private
//! `PYTHONUSERBASE` dependency isolation, bounded log streaming, HTTP/SSE
//! client, and process supervision.

pub(crate) mod client;
pub(crate) mod launch;
pub(crate) mod logs;
pub(crate) mod python;
pub(crate) mod supervisor;

pub(crate) use client::ExtensionClient;
pub(crate) use supervisor::ExtensionSupervisor;
