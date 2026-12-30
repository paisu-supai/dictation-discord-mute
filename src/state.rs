use crate::config::ControlMode;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceSession {
    pub connection_epoch: u64,
    pub channel_id: String,
    pub call_epoch: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioState {
    Muted,
    Unmuted,
    Deafened,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscordVoiceState {
    Unknown,
    NotInCall,
    InCall {
        session: VoiceSession,
        audio: AudioState,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestId(pub u64);
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MuteOwnership {
    None,
    Acquiring {
        session: VoiceSession,
        id: RequestId,
        deadline: u64,
        acked: bool,
        observed: bool,
        release_requested: bool,
    },
    Owned {
        session: VoiceSession,
    },
    PendingUnmute {
        session: VoiceSession,
        at: u64,
    },
    Releasing {
        session: VoiceSession,
        id: RequestId,
        deadline: u64,
    },
    Resynchronizing {
        session: VoiceSession,
        deadline: u64,
    },
}
use AudioState as A;
use DiscordVoiceState as V;
use MuteOwnership as O;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    SetMute(RequestId, bool),
    Refresh,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectorEvent {
    Started,
    Stopped,
    Restarted,
}
impl From<DetectorEvent> for Event {
    fn from(event: DetectorEvent) -> Self {
        Self::Recording(event != DetectorEvent::Stopped)
    }
}
pub enum Event {
    Recording(bool),
    Pause(bool),
    Shutdown,
    Tick,
    Discord(u64, Update),
}
pub enum Update {
    Voice(V),
    Disconnected,
    Result(RequestId, bool),
    Conflict,
    Snapshot(V),
}
#[derive(Default)]
pub struct RecordingSession {
    pub recording: bool,
    epoch: u64,
    manually_unmuted_in_epoch: Option<u64>,
    failed_in_epoch: Option<u64>,
}
pub struct Controller {
    pub voice: V,
    pub ownership: O,
    pub capture: RecordingSession,
    pub paused: bool,
    pub shutdown: bool,
    pub warning: bool,
    pub epoch: u64,
    mode: ControlMode,
    delay: u64,
    sequence: u64,
}
impl Controller {
    pub fn new(mode: ControlMode, delay: u64) -> Self {
        Self {
            voice: V::Unknown,
            ownership: O::None,
            capture: RecordingSession::default(),
            paused: false,
            shutdown: false,
            warning: false,
            epoch: 1,
            mode,
            delay,
            sequence: 0,
        }
    }
    pub fn idle(&self) -> bool {
        !self.capture.recording && self.ownership == O::None
    }
    fn abandon(&mut self) {
        self.warning |= self.ownership != O::None;
        self.ownership = O::None;
        self.capture.failed_in_epoch = Some(self.capture.epoch);
    }
    fn observe(&mut self, v: V, snapshot: bool, now: u64) {
        if let V::InCall { session, .. } = &v
            && session.connection_epoch != self.epoch
        {
            return;
        }
        let same =
            matches!((&self.voice,&v),(V::InCall{session:a,..},V::InCall{session:b,..}) if a==b);
        if !same {
            if self.mode == ControlMode::Rpc {
                self.capture.failed_in_epoch = None;
            } else if matches!(self.ownership, O::Acquiring { .. } | O::Owned { .. }) {
                self.capture.failed_in_epoch = Some(self.capture.epoch);
            }
            self.warning |= self.ownership != O::None;
            self.ownership = O::None;
        } else if let V::InCall { session, audio } = &v {
            match audio {
                A::Deafened => self.ownership = O::None,
                A::Unmuted => {
                    if matches!(
                        self.voice,
                        V::InCall {
                            audio: A::Muted,
                            ..
                        }
                    ) && !matches!(self.ownership, O::Releasing { .. })
                    {
                        self.capture.manually_unmuted_in_epoch = Some(self.capture.epoch)
                    }
                    if !matches!(
                        self.ownership,
                        O::Acquiring {
                            observed: false,
                            ..
                        }
                    ) {
                        self.ownership = O::None
                    }
                }
                A::Muted => match &mut self.ownership {
                    O::Acquiring { observed, .. } => *observed = true,
                    O::Resynchronizing { .. } if snapshot => {
                        self.ownership = O::Owned {
                            session: session.clone(),
                        }
                    }
                    O::Resynchronizing { deadline, .. } if now >= *deadline => self.abandon(),
                    O::None
                    | O::Owned { .. }
                    | O::PendingUnmute { .. }
                    | O::Releasing { .. }
                    | O::Resynchronizing { .. } => {}
                },
            }
        }
        self.voice = v
    }
    pub fn step(&mut self, now: u64, event: Event) -> Option<Action> {
        if let Event::Discord(e, ..) = &event
            && *e != self.epoch
        {
            return None;
        }
        if let O::Acquiring { deadline, .. }
        | O::Releasing { deadline, .. }
        | O::Resynchronizing { deadline, .. } = &self.ownership
            && now >= *deadline
        {
            self.abandon()
        }
        match event {
            Event::Tick => {}
            Event::Recording(on) => {
                if on {
                    self.capture.epoch += 1
                }
                self.capture.recording = on
            }
            Event::Pause(on) => self.paused = on,
            Event::Shutdown => self.shutdown = true,
            Event::Discord(epoch, update) => {
                debug_assert_eq!(epoch, self.epoch);
                match update {
                    Update::Disconnected => {
                        self.observe(V::Unknown, false, now);
                        self.epoch += 1
                    }
                    Update::Voice(v) => self.observe(v, false, now),
                    Update::Snapshot(v) => self.observe(v, true, now),
                    Update::Conflict => {
                        if let O::Owned { session } | O::PendingUnmute { session, .. } =
                            &self.ownership
                        {
                            self.ownership = O::Resynchronizing {
                                session: session.clone(),
                                deadline: now + 1500,
                            };
                        } else {
                            self.observe(V::Unknown, false, now);
                        }
                        return Some(Action::Refresh);
                    }
                    Update::Result(id, ok) => match &mut self.ownership {
                        O::Acquiring {
                            id: pending, acked, ..
                        } if id == *pending => {
                            if ok {
                                *acked = true
                            } else {
                                self.abandon()
                            }
                        }
                        O::Releasing { id: pending, .. } if id == *pending && !ok => self.abandon(),
                        O::Acquiring { .. }
                        | O::Releasing { .. }
                        | O::None
                        | O::Owned { .. }
                        | O::PendingUnmute { .. }
                        | O::Resynchronizing { .. } => {}
                    },
                }
            }
        }
        let force = self.paused || self.shutdown;
        let want = !force
            && self.capture.recording
            && self.capture.failed_in_epoch != Some(self.capture.epoch)
            && self.capture.manually_unmuted_in_epoch != Some(self.capture.epoch);
        let V::InCall { session, audio } = &self.voice else {
            return None;
        };
        let session = session.clone();
        match &mut self.ownership {
            O::None => {
                if want && *audio == A::Unmuted {
                    self.sequence += 1;
                    let id = RequestId(self.sequence);
                    self.ownership = O::Acquiring {
                        session,
                        id,
                        acked: false,
                        observed: false,
                        deadline: now + 1500,
                        release_requested: false,
                    };
                    return Some(Action::SetMute(id, true));
                }
                return None;
            }
            O::Acquiring {
                acked,
                observed,
                release_requested,
                ..
            } => {
                *release_requested = !want;
                if !*observed || (!*acked && self.mode == ControlMode::Rpc) {
                    return None;
                }
                if !*release_requested {
                    self.ownership = O::Owned { session };
                    return None;
                }
            }
            O::Owned { .. } => {
                if want {
                    return None;
                }
                if !force && self.delay > 0 {
                    self.ownership = O::PendingUnmute {
                        session,
                        at: now + self.delay,
                    };
                    return None;
                }
            }
            O::PendingUnmute { at, .. } => {
                if want {
                    self.ownership = O::Owned { session };
                    return None;
                }
                if !force && now < *at {
                    return None;
                }
            }
            O::Releasing { .. } | O::Resynchronizing { .. } => return None,
        }
        if *audio != A::Muted {
            self.abandon();
            return None;
        }
        self.sequence += 1;
        let id = RequestId(self.sequence);
        self.ownership = O::Releasing {
            session,
            id,
            deadline: now + 1500,
        };
        Some(Action::SetMute(id, false))
    }
}
