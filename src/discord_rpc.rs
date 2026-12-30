use crate::{
    auth::{Auth, Failure, Grant, covers, scopes},
    config::ControlMode,
    logging::Probe,
    pipe::Pipe,
    state::*,
    wincred::Secret,
};
use Failure::{Blocked, Retry};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Instant;
use std::{collections::HashMap, path::PathBuf, sync::mpsc::TryRecvError, time::Duration};
use zeroize::Zeroizing;

enum Command {
    Authorize(Zeroizing<String>),
    Authenticate,
    Subscribe,
    Channel(u64),
    Settings(u64),
    Set(RequestId, bool, u64),
}
impl Command {
    fn name(&self) -> &'static str {
        match self {
            Self::Authorize(..) => "AUTHORIZE",
            Self::Authenticate => "AUTHENTICATE",
            Self::Subscribe => "SUBSCRIBE",
            Self::Channel(..) => "GET_SELECTED_VOICE_CHANNEL",
            Self::Settings(..) => "GET_VOICE_SETTINGS",
            Self::Set(..) => "SET_VOICE_SETTINGS",
        }
    }
}
pub struct Rpc {
    probe: Probe,
    notification: Option<(bool, u64, Instant)>,
    #[cfg(test)]
    pub(crate) pipes: std::collections::VecDeque<Pipe>,
    pub auth: Auth,
    mode: ControlMode,
    pipe: Option<Pipe>,
    pending: HashMap<String, (Command, u64, Instant)>,
    next: u64,
    backoff: u64,
    nonce: u64,
    channel: Option<VoiceSession>,
    rev: u64,
    ready: bool,
    access: Option<(Secret, u64)>,
    reauth: bool,
    subscriptions: u8,
    pub needs_login: bool,
}
fn audio(v: &Value) -> Result<AudioState, Failure> {
    let deaf = v["deaf"].as_bool().ok_or(Retry)?;
    let mute = v["mute"].as_bool().ok_or(Retry)?;
    Ok(if deaf {
        AudioState::Deafened
    } else if mute {
        AudioState::Muted
    } else {
        AudioState::Unmuted
    })
}
impl Rpc {
    pub fn new(id: String, mode: ControlMode, local: PathBuf) -> Self {
        let auth = Auth::new(id, local);
        Self {
            #[cfg(test)]
            pipes: Default::default(),
            probe: Probe::default(),
            notification: None,
            needs_login: auth.blocked,
            auth,
            mode,
            pipe: None,
            pending: HashMap::new(),
            next: 0,
            backoff: 500,
            nonce: 0,
            channel: None,
            rev: 0,
            ready: false,
            access: None,
            reauth: false,
            subscriptions: 0,
        }
    }
    #[cfg(test)]
    pub(crate) fn with_access(mut self, secret: Secret, until: u64) -> Self {
        self.access = Some((secret, until));
        self
    }
    pub fn probe(&mut self, output: impl FnMut(String) + Send + 'static) {
        self.probe.output = Some(Box::new(output));
    }
    pub fn authorizing(&self) -> bool {
        self.pending
            .values()
            .any(|(c, _, _)| matches!(c, Command::Authorize(..)))
    }
    pub fn auth_busy(&self) -> bool {
        self.auth.busy() || self.authorizing()
    }
    pub fn connected(&self) -> bool {
        self.pipe.is_some()
    }
    pub(crate) fn attach(&mut self, pipe: Pipe, now: u64) -> Result<(), Failure> {
        self.probe.begin("READY");
        pipe.send(
            0,
            &serde_json::to_vec(&json!({"v":1,"client_id":self.auth.store.0})).unwrap(),
        )
        .map_err(|_| Retry)?;
        self.pipe = Some(pipe);
        self.next = now + 10000;
        Ok(())
    }
    fn send(
        &mut self,
        cmd: &str,
        args: Value,
        evt: Option<&str>,
        pending: Command,
        now: u64,
    ) -> Result<(), Failure> {
        self.nonce += 1;
        let nonce = self.nonce.to_string();
        let mut v = json!({"cmd":cmd,"args":args,"nonce":nonce});
        if let Some(name) = evt {
            v["evt"] = name.into()
        }
        let timeout = if matches!(pending, Command::Authorize(..)) {
            120000
        } else {
            10000
        };
        let sent = Instant::now();
        if self
            .pipe
            .as_ref()
            .is_none_or(|p| p.send(1, &serde_json::to_vec(&v).unwrap()).is_err())
        {
            self.probe.report(pending.name(), false, sent);
            return Err(Retry);
        }
        self.pending.insert(nonce, (pending, now + timeout, sent));
        Ok(())
    }
    fn login(&mut self, now: u64) -> Result<(), Failure> {
        if self.auth.busy() {
            return Ok(());
        }
        if let Some((secret, expires)) = &self.access
            && now < *expires
        {
            return self.send(
                "AUTHENTICATE",
                json!({"access_token":secret.0.as_str()}),
                None,
                Command::Authenticate,
                now,
            );
        }
        if !self.reauth {
            if self.auth.blocked {
                return Err(Blocked);
            }
            if let Some(secret) = self.auth.refresh_token()? {
                self.probe.begin("token_refresh");
                return self.auth.start(self.mode, Grant::Refresh(secret));
            }
        }
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(|_| Blocked)?;
        let verifier = Zeroizing::new(B64.encode(bytes));
        let challenge = B64.encode(Sha256::digest(verifier.as_bytes()));
        self.send("AUTHORIZE",json!({"client_id":self.auth.store.0,"scopes":scopes(self.mode),"code_challenge_method":"S256","code_challenge":challenge}),None,Command::Authorize(verifier),now)
    }
    fn settings(&mut self, now: u64) -> Result<(), Failure> {
        self.send(
            "GET_VOICE_SETTINGS",
            json!({}),
            None,
            Command::Settings(self.rev),
            now,
        )
    }
    fn channel(&mut self, epoch: u64, id: &Value, now: u64) -> Result<Update, Failure> {
        self.rev += 1;
        if id.is_null() {
            self.channel = None;
            return Ok(Update::Voice(DiscordVoiceState::NotInCall));
        }
        let channel_id = id.as_str().filter(|s| !s.is_empty()).ok_or(Retry)?.into();
        self.channel = Some(VoiceSession {
            connection_epoch: epoch,
            channel_id,
            call_epoch: self.rev,
        });
        self.settings(now)?;
        Ok(Update::Voice(DiscordVoiceState::Unknown))
    }
    fn voice(&self, v: &Value) -> Result<DiscordVoiceState, Failure> {
        Ok(DiscordVoiceState::InCall {
            session: self.channel.clone().ok_or(Retry)?,
            audio: audio(v)?,
        })
    }
    fn receive(&mut self, bytes: &[u8], epoch: u64, now: u64) -> Result<Option<Update>, Failure> {
        let v: Value = serde_json::from_slice(bytes).map_err(|_| Retry)?;
        let evt = v["evt"].as_str();
        let data = &v["data"];
        if v["cmd"] == "DISPATCH" {
            match evt {
                Some("READY") if !self.ready => {
                    self.probe.end("READY", true);
                    self.ready = true;
                    self.login(now)?
                }
                Some("VOICE_CHANNEL_SELECT") if self.subscriptions == 2 => {
                    return self
                        .channel(epoch, data.get("channel_id").ok_or(Retry)?, now)
                        .map(Some);
                }
                Some("VOICE_SETTINGS_UPDATE") if self.channel.is_some() => {
                    self.rev += 1;
                    let voice = self.voice(data);
                    let expected = self.notification.map(|(on, ..)| on);
                    let ok = voice.is_ok()
                        && expected.is_none_or(|on| {
                            audio(data)
                                == Ok(if on {
                                    AudioState::Muted
                                } else {
                                    AudioState::Unmuted
                                })
                        });
                    let since = self.notification.map_or_else(Instant::now, |(_, _, t)| t);
                    self.probe.report("VOICE_SETTINGS_UPDATE", ok, since);
                    if ok {
                        self.notification = None;
                    }
                    return Ok(Some(match voice {
                        Ok(state) => Update::Voice(state),
                        Err(_) => Update::Conflict,
                    }));
                }
                _ => {}
            }
            return Ok(None);
        }
        let nonce = v["nonce"].as_str().ok_or(Retry)?;
        let Some((cmd, _, sent)) = self.pending.remove(nonce) else {
            return Ok(None);
        };
        let ok = evt != Some("ERROR")
            && v["cmd"] == cmd.name()
            && match &cmd {
                Command::Authorize(..) => data["code"].is_string(),
                Command::Authenticate => covers(self.mode, &data["scopes"]),
                Command::Set(_, on, _) => {
                    audio(data)
                        == Ok(if *on {
                            AudioState::Muted
                        } else {
                            AudioState::Unmuted
                        })
                }
                _ => true,
            };
        self.probe.report(cmd.name(), ok, sent);
        if evt == Some("ERROR") {
            return match cmd {
                Command::Set(id, ..) => Ok(Some(Update::Result(id, false))),
                Command::Authorize(..) | Command::Authenticate | Command::Subscribe => Err(Blocked),
                Command::Channel(..) | Command::Settings(..) => Err(Retry),
            };
        }
        if v["cmd"] != cmd.name() {
            return Err(Retry);
        }
        match cmd {
            Command::Authorize(verifier) => {
                self.probe.begin("token_exchange");
                self.auth.start(
                    self.mode,
                    Grant::Code(data["code"].as_str().ok_or(Blocked)?.into(), verifier),
                )?
            }
            Command::Authenticate => {
                if !ok {
                    return Err(Blocked);
                }
                for e in ["VOICE_SETTINGS_UPDATE", "VOICE_CHANNEL_SELECT"] {
                    self.send("SUBSCRIBE", json!({}), Some(e), Command::Subscribe, now)?
                }
            }
            Command::Subscribe => {
                self.subscriptions += 1;
                if self.subscriptions == 2 {
                    self.probe.end("reconnect", true);
                    self.backoff = 500;
                    self.send(
                        "GET_SELECTED_VOICE_CHANNEL",
                        json!({}),
                        None,
                        Command::Channel(self.rev),
                        now,
                    )?
                }
            }
            Command::Channel(rev) => {
                if rev == self.rev {
                    return self
                        .channel(
                            epoch,
                            if data.is_null() {
                                data
                            } else {
                                data.get("id").ok_or(Retry)?
                            },
                            now,
                        )
                        .map(Some);
                }
            }
            Command::Settings(rev) => {
                if rev == self.rev {
                    return Ok(Some(Update::Snapshot(self.voice(data)?)));
                }
            }
            Command::Set(id, _, rev) => {
                if ok && rev == self.rev {
                    self.settings(now)?
                }
                return Ok(Some(Update::Result(id, ok)));
            }
        }
        Ok(None)
    }
    pub fn action(
        &mut self,
        a: Action,
        now: u64,
        key: impl FnOnce() -> bool,
    ) -> Result<(), Failure> {
        match a {
            Action::Refresh => self.settings(now),
            Action::SetMute(id, on) => {
                if self.probe.output.is_some() {
                    self.finish_notification();
                    self.notification = Some((on, now + 1500, Instant::now()));
                }
                match self.mode {
                    ControlMode::Rpc => self.send(
                        "SET_VOICE_SETTINGS",
                        json!({"mute":on}),
                        None,
                        Command::Set(id, on, self.rev),
                        now,
                    ),
                    ControlMode::RpcReadKeybind => {
                        if key() {
                            Ok(())
                        } else {
                            Err(Retry)
                        }
                    }
                }
            }
        }
    }
    fn finish_notification(&mut self) {
        if let Some((_, _, sent)) = self.notification.take() {
            self.probe.report("VOICE_SETTINGS_UPDATE", false, sent);
        }
    }
    fn cancel_pending(&mut self) {
        self.finish_notification();
        for (_, (cmd, _, sent)) in self.pending.drain() {
            self.probe.report(cmd.name(), false, sent);
        }
        self.probe.cancel();
    }
    pub fn reset(&mut self, now: u64, reauth: bool) {
        self.pipe = None;
        self.cancel_pending();
        self.probe.begin("reconnect");
        self.rev += 1;
        self.ready = false;
        self.channel = None;
        self.subscriptions = 0;
        self.next = now;
        if reauth {
            self.reauth = true;
            self.access = None;
            self.needs_login = false;
            self.auth.discard();
        }
    }
    pub fn fail(&mut self, now: u64, error: Failure) {
        self.reset(now + self.backoff, false);
        self.backoff = (self.backoff * 2).min(30000);
        if error == Blocked {
            self.needs_login = true
        }
    }
    pub fn poll(&mut self, now: u64, epoch: u64, idle: bool) -> Result<Option<Update>, Failure> {
        if self
            .notification
            .is_some_and(|(_, deadline, _)| now >= deadline)
        {
            self.finish_notification();
        }
        if let Some(result) = self.auth.poll(Duration::ZERO) {
            self.probe.end("token_refresh", result.is_ok());
            self.probe.end("token_exchange", result.is_ok());
            let t = result?;
            self.reauth = false;
            self.access = Some((t.access, now.saturating_add(t.ttl.saturating_mul(1000))));
            if self.ready {
                self.login(now)?
            }
        }
        if self.needs_login || self.auth.store.0.is_empty() {
            return Ok(None);
        }
        if idle
            && self
                .access
                .as_ref()
                .is_some_and(|(_, exp)| now + 300000 >= *exp)
        {
            self.access = None;
            self.reset(now, false);
            return Ok(Some(Update::Disconnected));
        }
        if self.pipe.is_none() && now >= self.next && !self.auth.busy() {
            #[cfg(test)]
            let pipe = self.pipes.pop_front().expect("unexpected connection");
            #[cfg(not(test))]
            let pipe = {
                let mut since = Instant::now();
                Pipe::discord(|name, ok| {
                    self.probe.report(name, ok, since);
                    since = Instant::now();
                })
                .map_err(|_| Retry)?
            };
            self.attach(pipe, now)?
        }
        if self.pipe.is_some() {
            if (!self.ready && now >= self.next)
                || self.pending.values().any(|(_, until, _)| now >= *until)
            {
                return Err(Retry);
            }
            for _ in 0..32 {
                let rx = &self.pipe.as_ref().ok_or(Retry)?.rx;
                match rx.try_recv() {
                    Ok(bytes) => {
                        if let Some(update) = self.receive(&bytes, epoch, now)? {
                            return Ok(Some(update));
                        }
                    }
                    Err(TryRecvError::Disconnected) => return Err(Retry),
                    Err(TryRecvError::Empty) => break,
                }
            }
        }
        Ok(None)
    }
    pub fn shutdown(&mut self, state: &mut Controller, now: u64, mut key: impl FnMut() -> bool) {
        let start = std::time::Instant::now();
        let mut event = Event::Shutdown;
        loop {
            let t = now + start.elapsed().as_millis() as u64;
            if let Some(action) = state.step(t, event)
                && self.action(action, t, &mut key).is_err()
                && let Action::SetMute(id, ..) = action
            {
                state.step(t, Event::Discord(state.epoch, Update::Result(id, false)));
            }
            if state.ownership == MuteOwnership::None {
                break;
            }
            event = match self.poll(t, state.epoch, false) {
                Ok(Some(update)) => Event::Discord(state.epoch, update),
                Ok(None) => {
                    std::thread::sleep(Duration::from_millis(5));
                    Event::Tick
                }
                Err(_) => Event::Discord(state.epoch, Update::Disconnected),
            };
        }
        self.pipe = None;
        let saved = self.auth.poll(
            Duration::from_secs(4)
                .saturating_sub(start.elapsed())
                .min(Duration::from_secs(3)),
        );
        let ok = saved.is_some_and(|result| result.is_ok());
        self.probe.end("token_refresh", ok);
        self.probe.end("token_exchange", ok);
        self.cancel_pending();
    }
}
