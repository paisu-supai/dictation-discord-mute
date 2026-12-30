use crate::{config::executable, state::DetectorEvent};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key(pub String, pub String);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Cold,
    Created,
    Resync,
    State,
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
        use Phase::*;
        let before = self.recording();
        let mut crossed = false;
        for change in changes {
            match change {
                Change::Session(key, origin, on) => {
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
                        || (origin == Origin::State && old == Some(&PreexistingActive))
                    {
                        PreexistingActive
                    } else {
                        Active
                    };
                    self.0.insert(key, phase);
                }
                Change::Removed(key) => {
                    self.0.remove(&key);
                }
                Change::DeviceRemoved(device) => self.0.retain(|k, _| k.0 != device),
            }
            crossed |= !self.recording();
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
pub use backend::{Command, watch};
