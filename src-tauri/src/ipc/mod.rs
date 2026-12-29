//! Agent-native IPC: local named-pipe server (stage 2: reads + validated writes).
//!
//! One pipe per interactive session, owner-SID DACL, remote clients
//! rejected, NDJSON frames. The server runs on its own threads and
//! only ever reaches state through `control::service` (reads) and
//! `control::write` (validated writes); it never touches the hook
//! callback or the safety convergence lock.
//! See `docs/AGENT-NATIVE.md`.

pub mod events;

#[cfg(windows)]
pub mod acl;
#[cfg(windows)]
pub mod server;

use events::EventHub;
use std::sync::Arc;

/// Start the IPC server and the state-meta event watcher. Failure to
/// create the pipe (for example another instance already owns the
/// name) is logged and non-fatal: keyboard control must never depend
/// on the agent surface being up.
pub fn spawn(app: tauri::AppHandle) -> Arc<EventHub> {
    let hub = Arc::new(EventHub::new());
    #[cfg(windows)]
    {
        events::spawn_watcher(app.clone(), hub.clone());
        server::spawn(app, hub.clone());
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        tracing::info!("agent IPC pipe is Windows-only; not started on this OS");
    }
    hub
}
