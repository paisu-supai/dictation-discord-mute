use crate::{
    config::executable,
    wasapi::{Key, Origin, ProbeEvent, ProbeMessage, ProbeSessionState},
};
use std::collections::HashMap;

pub const PRESETS: [&str; 4] = [
    "TextInputHost.exe",
    "soniox.exe",
    "Wispr Flow.exe",
    "AquaVoice.exe",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CandidateStatus {
    Confirmed,
    ActiveNow,
    StoppedUnconfirmed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedCandidate {
    pub executable: String,
    pub display_name: String,
    pub status: CandidateStatus,
    pub last_pid: u32,
}

struct ActiveSession {
    executable: String,
    pid: u32,
    origin: Origin,
}

#[derive(Default)]
pub struct LiveDetectorState {
    active: HashMap<Key, ActiveSession>,
    history: HashMap<String, DetectedCandidate>,
}

impl LiveDetectorState {
    pub fn apply(&mut self, msg: &ProbeMessage) {
        match msg {
            ProbeMessage::Ready => {}
            ProbeMessage::Event(ev) => self.observe(ev),
            ProbeMessage::DeviceRemoved(id) => self.active.retain(|key, _| &key.0 != id),
            ProbeMessage::Resynced | ProbeMessage::Stopped | ProbeMessage::Error(_) => {
                self.active.clear()
            }
        }
    }

    fn observe(&mut self, ev: &ProbeEvent) {
        let Some(exe) = executable(&ev.process) else {
            return;
        };
        let key = Key(ev.device_id.clone(), ev.session_id.clone());
        let candidate = self
            .history
            .entry(exe.clone())
            .or_insert_with(|| DetectedCandidate {
                executable: exe.clone(),
                display_name: ev.process.clone(),
                status: CandidateStatus::StoppedUnconfirmed,
                last_pid: ev.pid,
            });
        candidate.last_pid = ev.pid;
        if ev.state == ProbeSessionState::Active {
            if self
                .active
                .get(&key)
                .is_some_and(|s| s.executable == exe && s.pid == ev.pid)
            {
                return;
            }
            self.active.insert(
                key,
                ActiveSession {
                    executable: exe,
                    pid: ev.pid,
                    origin: ev.origin,
                },
            );
        } else if let Some(start) = self.active.remove(&key)
            && start.executable == exe
            && start.pid == ev.pid
            && matches!(start.origin, Origin::Created | Origin::State)
            && ev.origin == Origin::State
        {
            candidate.status = CandidateStatus::Confirmed;
        }
    }

    pub fn candidates(&self) -> Vec<DetectedCandidate> {
        let mut by_exe = self.history.clone();
        for session in self.active.values() {
            if let Some(candidate) = by_exe.get_mut(&session.executable) {
                candidate.status = candidate.status.min(CandidateStatus::ActiveNow);
            }
        }
        let mut list: Vec<_> = by_exe.into_values().collect();
        list.sort_by(|a, b| (a.status, &a.display_name).cmp(&(b.status, &b.display_name)));
        list
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessInputError {
    Invalid,
    Duplicate,
    Limit,
}

pub fn add_process(list: &mut Vec<String>, raw: &str) -> Result<String, ProcessInputError> {
    let name = executable(raw).ok_or(ProcessInputError::Invalid)?;
    if list.iter().any(|s| executable(s).as_ref() == Some(&name)) {
        return Err(ProcessInputError::Duplicate);
    }
    if list.len() >= 64 {
        return Err(ProcessInputError::Limit);
    }
    list.push(name.clone());
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use CandidateStatus::*;
    use Origin::*;
    use ProbeSessionState::*;

    fn event(
        device: &str,
        session: &str,
        name: &str,
        origin: Origin,
        state: ProbeSessionState,
    ) -> ProbeMessage {
        ProbeMessage::Event(ProbeEvent {
            device_id: device.into(),
            session_id: session.into(),
            pid: 42,
            process: name.into(),
            origin,
            state,
        })
    }
    #[test]
    fn confirms_only_live_activation_followed_by_state_stop() {
        for origin in [Created, State] {
            for stop in [Inactive, Expired] {
                let mut model = LiveDetectorState::default();
                model.apply(&event("a", "1", "App.exe", origin, Active));
                assert_eq!(model.candidates()[0].status, ActiveNow);
                model.apply(&event("a", "1", "app.EXE", State, stop));
                assert_eq!(model.candidates()[0].status, Confirmed);
                model.apply(&ProbeMessage::Resynced);
                assert_eq!(model.candidates()[0].status, Confirmed);
            }
        }
    }
    #[test]
    fn preexisting_sessions_need_a_new_start() {
        for origin in [Cold, Resync] {
            let mut model = LiveDetectorState::default();
            model.apply(&event("a", "1", "App.exe", origin, Active));
            model.apply(&event("a", "1", "App.exe", State, Active));
            model.apply(&event("a", "1", "App.exe", State, Inactive));
            assert_eq!(model.candidates()[0].status, StoppedUnconfirmed);
            model.apply(&event("a", "1", "App.exe", State, Active));
            model.apply(&event("a", "1", "App.exe", State, Expired));
            assert_eq!(model.candidates()[0].status, Confirmed);
        }
    }
    #[test]
    fn disappearance_or_snapshot_stop_cannot_confirm() {
        for msg in [
            ProbeMessage::DeviceRemoved("a".into()),
            ProbeMessage::Resynced,
            ProbeMessage::Stopped,
            event("a", "1", "app", Resync, Inactive),
        ] {
            let mut model = LiveDetectorState::default();
            model.apply(&event("a", "1", "app", Created, Active));
            model.apply(&msg);
            model.apply(&event("a", "1", "app", State, Expired));
            assert_eq!(model.candidates()[0].status, StoppedUnconfirmed);
        }
    }
    #[test]
    fn same_process_on_other_device_or_session_cannot_confirm() {
        let mut model = LiveDetectorState::default();
        model.apply(&event("a", "1", "app", Created, Active));
        model.apply(&event("b", "1", "app", State, Inactive));
        model.apply(&event("a", "2", "app", State, Expired));
        model.apply(&ProbeMessage::DeviceRemoved("b".into()));
        assert_eq!(model.candidates()[0].status, ActiveNow);
        model.apply(&event("a", "1", "other", State, Expired));
        assert!(model.candidates().iter().all(|c| c.status != Confirmed));
    }
    #[test]
    fn aggregate_and_sort_by_confidence_then_display_name() {
        let mut model = LiveDetectorState::default();
        for name in ["Z.exe", "B.exe", "A.exe", "C.exe"] {
            model.apply(&event("d", name, name, Created, Active));
        }
        model.apply(&event("d", "Z.exe", "z", State, Inactive));
        model.apply(&event("d", "2", "Z.exe", State, Active));
        model.apply(&event("d", "C.exe", "C.exe", Resync, Inactive));
        let list = model.candidates();
        assert_eq!(
            list.iter()
                .map(|c| (c.display_name.as_str(), c.status))
                .collect::<Vec<_>>(),
            [
                ("Z.exe", Confirmed),
                ("A.exe", ActiveNow),
                ("B.exe", ActiveNow),
                ("C.exe", StoppedUnconfirmed)
            ]
        );
    }
    #[test]
    fn reject_discord_placeholders_and_invalid_names() {
        let mut model = LiveDetectorState::default();
        let mut list = vec![];
        for raw in [
            "(unknown)",
            "(multi-process)",
            "Discord.exe",
            "DiscordPTB",
            "discordcanary.EXE",
            "DiscordDevelopment.exe",
            "a/b",
            "bad*",
            " foo",
            "",
        ] {
            model.apply(&event("a", "1", raw, State, Active));
            assert_eq!(add_process(&mut list, raw), Err(ProcessInputError::Invalid));
        }
        assert!(model.candidates().is_empty() && list.is_empty());
    }
    #[test]
    fn normalize_and_enforce_unique_process_limit() {
        let mut list = vec![PRESETS[0].into()];
        assert_eq!(
            add_process(&mut list, "textinputhost"),
            Err(ProcessInputError::Duplicate)
        );
        assert_eq!(
            add_process(&mut list, "Wispr Flow").unwrap(),
            "wispr flow.exe"
        );
        for i in 2..64 {
            add_process(&mut list, &i.to_string()).unwrap();
        }
        assert_eq!(
            add_process(&mut list, "extra"),
            Err(ProcessInputError::Limit)
        );
        assert_eq!(list.len(), 64);
    }
}
