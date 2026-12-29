//! Agent-native control service (stage 2: reads + validated writes).
//!
//! Tauri-independent surface over `AppState`: the named-pipe IPC
//! layer calls these functions, and writes route through the same
//! validation and ordering path as GUI commands. `service` is the
//! read side (status/devices/doctor/schema); `write` is plan
//! preview/apply/undo plus the direct single-operation writes.
//! Nothing here touches the hook callback. See
//! `docs/AGENT-NATIVE.md`.

pub mod service;
pub mod write;
