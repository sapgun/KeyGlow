//! Agent-native control service (stage 1: read-only).
//!
//! Tauri-independent read surface over `AppState`: the named-pipe IPC
//! layer calls these functions, and stage 2 will route writes through
//! the same service so GUI and agent requests share one validation and
//! ordering path. Nothing here mutates state, writes settings, or
//! touches the hook callback. See `docs/AGENT-NATIVE.md`.

pub mod service;
