//! State-meta event hub and watcher.
//!
//! Events are derived by diffing `control::service` snapshots on a
//! dedicated watcher thread (250 ms). That is deliberate: GUI emit
//! sites are scattered across command handlers, and physical layer
//! switches have no emit site at all, so subscribing to emits would
//! miss transitions and couple the agent surface to UI plumbing.
//! Diffing covers every meta transition uniformly, touches no command
//! path, and can never backpressure the hook: publishing is a bounded
//! in-memory queue push, and a slow subscriber gets `resync_required`
//! with a fresh snapshot instead of blocking anyone.
//!
//! Payloads are state metadata only. No keystroke, scan-code, or
//! last-pressed-key data exists here (docs/AGENT-NATIVE.md).

use keyglow_protocol::{event_type, Event, RecentChange, StateSnapshot};
use parking_lot::{Condvar, Mutex};
use serde_json::json;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

const SUBSCRIBER_QUEUE_CAP: usize = 64;
const RECENT_CAP: usize = 32;
const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// One subscriber's bounded queue. The connection handler thread
/// blocks on `pop_timeout`; publishers never block.
pub struct SubscriberQueue {
    inner: Mutex<QueueInner>,
    ready: Condvar,
}

struct QueueInner {
    events: VecDeque<Event>,
    closed: bool,
}

impl SubscriberQueue {
    fn new() -> Self {
        Self {
            inner: Mutex::new(QueueInner {
                events: VecDeque::new(),
                closed: false,
            }),
            ready: Condvar::new(),
        }
    }

    /// Push one event. Returns false when the queue is full (lagged)
    /// or closed; the hub decides what lag means.
    fn try_push(&self, event: Event) -> bool {
        let mut inner = self.inner.lock();
        if inner.closed || inner.events.len() >= SUBSCRIBER_QUEUE_CAP {
            return false;
        }
        inner.events.push_back(event);
        self.ready.notify_one();
        true
    }

    /// Replace the backlog with a single resync event. A lagged
    /// consumer converges from the attached snapshot instead of
    /// replaying a stale backlog.
    fn replace_with_resync(&self, event: Event) {
        let mut inner = self.inner.lock();
        if inner.closed {
            return;
        }
        inner.events.clear();
        inner.events.push_back(event);
        self.ready.notify_one();
    }

    pub fn pop_timeout(&self, timeout: Duration) -> Option<Event> {
        let mut inner = self.inner.lock();
        loop {
            if let Some(event) = inner.events.pop_front() {
                return Some(event);
            }
            if inner.closed {
                return None;
            }
            let result = self.ready.wait_for(&mut inner, timeout);
            if result.timed_out() && inner.events.is_empty() && !inner.closed {
                return None;
            }
        }
    }

    pub fn close(&self) {
        let mut inner = self.inner.lock();
        inner.closed = true;
        self.ready.notify_all();
    }

    fn is_closed(&self) -> bool {
        self.inner.lock().closed
    }
}

struct HubInner {
    seq: u64,
    subscribers: Vec<Arc<SubscriberQueue>>,
    recent: VecDeque<RecentChange>,
}

pub struct EventHub {
    inner: Mutex<HubInner>,
}

impl EventHub {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(HubInner {
                seq: 0,
                subscribers: Vec::new(),
                recent: VecDeque::new(),
            }),
        }
    }

    pub fn subscribe(&self) -> Arc<SubscriberQueue> {
        let queue = Arc::new(SubscriberQueue::new());
        self.inner.lock().subscribers.push(queue.clone());
        queue
    }

    pub fn recent_changes(&self) -> Vec<RecentChange> {
        self.inner.lock().recent.iter().cloned().collect()
    }

    pub fn current_seq(&self) -> u64 {
        self.inner.lock().seq
    }

    /// Publish one meta event. `snapshot` is attached to the resync
    /// event sent to any subscriber whose queue is full.
    pub fn publish(
        &self,
        event_kind: &str,
        epoch: u64,
        revision: u64,
        data: serde_json::Value,
        snapshot: &StateSnapshot,
    ) {
        let (event, subscribers) = {
            let mut inner = self.inner.lock();
            inner.seq += 1;
            let seq = inner.seq;
            inner.recent.push_back(RecentChange {
                seq,
                event_type: event_kind.to_string(),
                epoch,
                revision,
            });
            while inner.recent.len() > RECENT_CAP {
                inner.recent.pop_front();
            }
            inner.subscribers.retain(|q| !q.is_closed());
            (
                Event::new(seq, epoch, revision, event_kind, data),
                inner.subscribers.clone(),
            )
        };
        for queue in subscribers {
            if !queue.try_push(event.clone()) && !queue.is_closed() {
                let resync = Event::new(
                    event.seq,
                    epoch,
                    revision,
                    event_type::RESYNC_REQUIRED,
                    json!({
                        "reason": "lagged",
                        "snapshot": snapshot,
                    }),
                );
                queue.replace_with_resync(resync);
            }
        }
    }
}

impl Default for EventHub {
    fn default() -> Self {
        Self::new()
    }
}

/// The diffable slice of runtime state. Revision changes without a
/// named transition still surface as `state_changed`, so an agent
/// watching the stream never misses that something moved.
#[derive(PartialEq)]
struct WatchedState {
    epoch: u64,
    revision: u64,
    effective_profile_id: String,
    match_reason: String,
    cat_lock: bool,
    active_layer_id: Option<String>,
    hook_active: bool,
    hook_error: Option<String>,
    device_signature: String,
    disabled_key_count: usize,
}

fn watched(app: &tauri::AppHandle) -> Option<(WatchedState, StateSnapshot)> {
    use tauri::Manager;
    let state = app.try_state::<crate::state::AppState>()?;
    let snapshot = crate::control::service::status(&state);
    let devices = crate::control::service::devices(&state);
    let mut signature = format!("available={};", devices.available);
    for device in &devices.devices {
        signature.push_str(&format!("{}:{};", device.id, device.has_input));
    }
    let watched = WatchedState {
        epoch: snapshot.safety_epoch,
        revision: snapshot.runtime_revision,
        effective_profile_id: snapshot.effective_profile_id.clone(),
        match_reason: snapshot.match_reason.clone(),
        cat_lock: snapshot.cat_lock,
        active_layer_id: snapshot.active_layer_id.clone(),
        hook_active: snapshot.hook_active,
        hook_error: snapshot.hook_error.clone(),
        device_signature: signature,
        disabled_key_count: snapshot.disabled_key_count,
    };
    Some((watched, snapshot))
}

/// Spawn the diff watcher. Daemon thread; ends with the process.
/// Polling at 250 ms keeps event latency low without any hook-path
/// involvement; the snapshot reads are short lock holds.
pub fn spawn_watcher(app: tauri::AppHandle, hub: Arc<EventHub>) {
    std::thread::Builder::new()
        .name("keyglow-ipc-events".into())
        .spawn(move || {
            let mut baseline: Option<WatchedState> = None;
            loop {
                std::thread::sleep(POLL_INTERVAL);
                let Some((current, snapshot)) = watched(&app) else {
                    continue;
                };
                let Some(previous) = baseline.replace(current) else {
                    continue;
                };
                let current = baseline.as_ref().expect("baseline just set");
                if *current == previous {
                    continue;
                }
                let epoch = snapshot.safety_epoch;
                let revision = snapshot.runtime_revision;
                let mut named = false;
                if current.epoch != previous.epoch {
                    named = true;
                    hub.publish(
                        event_type::EMERGENCY_EPOCH_BUMPED,
                        epoch,
                        revision,
                        json!({"safetyEpoch": epoch}),
                        &snapshot,
                    );
                }
                if current.effective_profile_id != previous.effective_profile_id
                    || current.match_reason != previous.match_reason
                {
                    named = true;
                    hub.publish(
                        event_type::PROFILE_CHANGED,
                        epoch,
                        revision,
                        json!({
                            "effectiveProfileId": snapshot.effective_profile_id,
                            "matchReason": snapshot.match_reason,
                        }),
                        &snapshot,
                    );
                }
                if current.cat_lock != previous.cat_lock {
                    named = true;
                    hub.publish(
                        event_type::CAT_LOCK_CHANGED,
                        epoch,
                        revision,
                        json!({"catLock": snapshot.cat_lock}),
                        &snapshot,
                    );
                }
                if current.active_layer_id != previous.active_layer_id {
                    named = true;
                    hub.publish(
                        event_type::LAYER_CHANGED,
                        epoch,
                        revision,
                        json!({"activeLayerId": snapshot.active_layer_id}),
                        &snapshot,
                    );
                }
                if current.hook_active != previous.hook_active
                    || current.hook_error != previous.hook_error
                {
                    named = true;
                    hub.publish(
                        event_type::HOOK_STATUS_CHANGED,
                        epoch,
                        revision,
                        json!({
                            "hookActive": snapshot.hook_active,
                            "hookError": snapshot.hook_error,
                        }),
                        &snapshot,
                    );
                }
                if current.device_signature != previous.device_signature {
                    named = true;
                    hub.publish(
                        event_type::DEVICE_CHANGED,
                        epoch,
                        revision,
                        json!({
                            "deviceCount": snapshot.device_count,
                            "devicesAvailable": snapshot.devices_available,
                        }),
                        &snapshot,
                    );
                }
                if !named && current.revision != previous.revision {
                    hub.publish(
                        event_type::STATE_CHANGED,
                        epoch,
                        revision,
                        json!({"disabledKeyCount": snapshot.disabled_key_count}),
                        &snapshot,
                    );
                }
            }
        })
        .expect("failed to start IPC event watcher thread");
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyglow_protocol::ProfileSummary;

    fn snapshot() -> StateSnapshot {
        StateSnapshot {
            hook_active: true,
            hook_error: None,
            layout_id: "tkl-ansi".into(),
            effective_profile_id: "default".into(),
            selected_profile_id: "default".into(),
            match_reason: "default".into(),
            manual_override: None,
            safety_paused: false,
            foreground_exe: None,
            auto_profile_enabled: true,
            cat_lock: false,
            active_layer_id: None,
            disabled_key_count: 0,
            profiles: vec![ProfileSummary {
                id: "default".into(),
                name: "Default".into(),
                layout: "tkl-ansi".into(),
                builtin: true,
                effective: true,
                disabled_key_count: 0,
                remap_count: 0,
                macro_count: 0,
                layer_count: 0,
            }],
            persisted: true,
            persist_error_kind: None,
            config_revision: 0,
            safety_epoch: 0,
            runtime_revision: 0,
            device_count: 0,
            devices_available: false,
        }
    }

    #[test]
    fn publish_assigns_monotonic_seq_and_records_recent() {
        let hub = EventHub::new();
        let queue = hub.subscribe();
        hub.publish(event_type::PROFILE_CHANGED, 1, 2, json!({}), &snapshot());
        hub.publish(event_type::CAT_LOCK_CHANGED, 1, 3, json!({}), &snapshot());
        let first = queue.pop_timeout(Duration::from_millis(10)).unwrap();
        let second = queue.pop_timeout(Duration::from_millis(10)).unwrap();
        assert_eq!(first.seq, 1);
        assert_eq!(second.seq, 2);
        assert_eq!(hub.recent_changes().len(), 2);
        assert_eq!(hub.current_seq(), 2);
    }

    #[test]
    fn lagged_subscriber_gets_resync_with_snapshot_not_backlog() {
        let hub = EventHub::new();
        let queue = hub.subscribe();
        for revision in 0..(SUBSCRIBER_QUEUE_CAP as u64 + 5) {
            hub.publish(
                event_type::STATE_CHANGED,
                0,
                revision,
                json!({}),
                &snapshot(),
            );
        }
        let event = queue.pop_timeout(Duration::from_millis(10)).unwrap();
        assert_eq!(event.event_type, event_type::RESYNC_REQUIRED);
        assert_eq!(event.data["reason"], json!("lagged"));
        assert_eq!(
            event.data["snapshot"]["effectiveProfileId"],
            json!("default")
        );
        // Backlog was replaced, not appended to.
        let mut drained = 1;
        while queue.pop_timeout(Duration::from_millis(1)).is_some() {
            drained += 1;
        }
        assert!(drained <= 6, "drained {drained}");
    }

    #[test]
    fn closed_subscriber_is_pruned_and_pop_returns_none() {
        let hub = EventHub::new();
        let queue = hub.subscribe();
        queue.close();
        hub.publish(event_type::STATE_CHANGED, 0, 1, json!({}), &snapshot());
        assert!(queue.pop_timeout(Duration::from_millis(1)).is_none());
    }
}
