pub use crate::rpc::RuntimeClient as Connection;
pub use ox_protocol::ui::{HostProfile, Intent, Signal};
pub use crate::live::LiveRoot;
pub use ox_protocol::ui::{Capability, History};
use std::path::Path;

pub fn list_roots() -> Result<Vec<LiveRoot>, String> { crate::live::list_living() }
pub fn stop_root(socket: &Path) -> Result<(), String> { crate::live::shutdown(socket) }
pub fn socket_path(client: &Connection) -> Option<&Path> {
    client.socket_path()
}
