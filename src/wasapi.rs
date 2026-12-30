use crate::{config::executable, state::DetectorEvent};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key(pub String, pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Cold,
    Created,
    Resync,
    State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeSessionState {
    Active,
    Inactive,
    Expired,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeEvent {
    pub device_id: String,
    pub session_id: String,
    pub pid: u32,
    pub process: String,
    pub state: ProbeSessionState,
    pub origin: Origin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProbeMessage {
    Ready,
    Event(ProbeEvent),
    DeviceRemoved(String),
    Resynced,
    Error(String),
    Stopped,
}

pub enum Change {
    Session(Key, Origin, bool),
    Removed(Key),
    DeviceRemoved(String),
}

#[derive(PartialEq, Eq)]
enum Phase {
    PreexistingActive,
    Inactive,
    Active,
}

pub fn matches_process(names: &[String], name: &str, system: bool, shared: bool) -> bool {
    !system && !shared && executable(name).is_some_and(|exe| names.contains(&exe))
}

#[derive(Default)]
pub struct WasapiTracker(HashMap<Key, Phase>);
impl WasapiTracker {
    pub fn recording(&self) -> bool {
        self.0.values().any(|v| *v == Phase::Active)
    }
    pub fn batch(&mut self, changes: impl IntoIterator<Item = Change>) -> Option<DetectorEvent> {
        self.apply(changes, false)
    }
    pub fn resync(&mut self, changes: impl IntoIterator<Item = Change>) -> Option<DetectorEvent> {
        self.apply(changes, true)
    }
    fn apply(
        &mut self,
        changes: impl IntoIterator<Item = Change>,
        replace: bool,
    ) -> Option<DetectorEvent> {
        use Phase::*;
        let before = self.recording();
        let mut previous = if replace {
            std::mem::take(&mut self.0)
        } else {
            HashMap::new()
        };
        let mut crossed = false;
        for change in changes {
            match change {
                Change::Session(key, origin, on) => {
                    let prior = previous.remove(&key);
                    let old = self.0.get(&key);
                    if origin == Origin::Cold && old.is_some() {
                        continue;
                    }
                    if origin == Origin::State && old.is_none() {
                        continue;
                    }
                    let phase = if !on {
                        Inactive
                    } else if origin == Origin::Cold
                        || (origin == Origin::Resync && prior == Some(PreexistingActive))
                        || (matches!(origin, Origin::State | Origin::Resync)
                            && old == Some(&PreexistingActive))
                    {
                        PreexistingActive
                    } else {
                        Active
                    };
                    self.0.insert(key, phase);
                }
                Change::Removed(key) => {
                    previous.remove(&key);
                    self.0.remove(&key);
                }
                Change::DeviceRemoved(device) => {
                    previous.retain(|k, _| k.0 != device);
                    self.0.retain(|k, _| k.0 != device);
                }
            }
            crossed |= !replace && !self.recording();
        }
        match (before, self.recording(), crossed) {
            (false, true, _) => Some(DetectorEvent::Started),
            (true, false, _) => Some(DetectorEvent::Stopped),
            (true, true, true) => Some(DetectorEvent::Restarted),
            _ => None,
        }
    }
}
mod backend;
pub use backend::{Command, RecordingReport, watch};
