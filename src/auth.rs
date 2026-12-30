use crate::{
    config::ControlMode,
    wincred::{Secret, Store},
};
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    thread,
    time::Duration,
};
use zeroize::Zeroizing;

pub fn scopes(mode: ControlMode) -> &'static [&'static str] {
    match mode {
        ControlMode::Rpc => &["rpc", "rpc.voice.read", "rpc.voice.write"],
        ControlMode::RpcReadKeybind => &["rpc", "rpc.voice.read"],
    }
}
pub fn covers(mode: ControlMode, v: &Value) -> bool {
    scopes(mode).iter().all(|s| {
        v.as_str()
            .is_some_and(|t| t.split_ascii_whitespace().any(|x| x == *s))
            || v.as_array().is_some_and(|a| a.iter().any(|x| x == s))
    })
}
pub enum Grant {
    Refresh(Secret),
    Code(String, Zeroizing<String>),
}
pub struct Tokens {
    pub access: Secret,
    refresh: Secret,
    pub ttl: u64,
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Failure {
    Retry,
    Blocked,
}
use Failure::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use ureq::unversioned::{
    resolver::DefaultResolver,
    transport::{ConnectionDetails, Connector, DefaultConnector, Transport},
};

#[derive(Debug, Clone, Default)]
struct ExchangePhase(Arc<AtomicBool>);
impl Connector for ExchangePhase {
    type Out = Box<dyn Transport>;
    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<()>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        let transport = DefaultConnector::default().connect(details, chained)?;
        if transport.is_some() {
            self.0.store(true, Ordering::Release);
        }
        Ok(transport)
    }
}
impl ExchangePhase {
    fn classify(&self, e: ureq::Error) -> Failure {
        match e {
            ureq::Error::StatusCode(429 | 500..=599) => Retry,
            ureq::Error::StatusCode(_) => Blocked,
            _ if !self.0.load(Ordering::Acquire) => Retry,
            _ => Blocked,
        }
    }
}
fn parse(mode: ControlMode, body: &str) -> Result<Tokens, Failure> {
    let v: Value = serde_json::from_str(body).map_err(|_| Blocked)?;
    if !covers(mode, &v["scope"]) {
        return Err(Blocked);
    }
    let field = |name: &str| {
        Secret::parse(v[name].as_str().ok_or(Blocked)?.as_bytes()).map_err(|_| Blocked)
    };
    Ok(Tokens {
        access: field("access_token")?,
        refresh: field("refresh_token")?,
        ttl: v["expires_in"].as_u64().filter(|v| *v > 0).ok_or(Blocked)?,
    })
}
fn exchange(id: String, mode: ControlMode, grant: Grant) -> Result<Tokens, Failure> {
    let mut fields = vec![("client_id", id.as_str())];
    match &grant {
        Grant::Refresh(t) => fields.extend([
            ("grant_type", "refresh_token"),
            ("refresh_token", t.0.as_str()),
        ]),
        Grant::Code(code, verifier) => fields.extend([
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("code_verifier", verifier.as_str()),
            ("redirect_uri", "https://127.0.0.1"),
        ]),
    }
    let phase = ExchangePhase::default();
    let config = ureq::Agent::config_builder()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(15)))
        .timeout_connect(Some(Duration::from_secs(5)))
        .build();
    let agent = ureq::Agent::with_parts(config, phase.clone(), DefaultResolver::default());
    let mut response = agent
        .post("https://discord.com/api/oauth2/token")
        .send_form(fields)
        .map_err(|e| phase.classify(e))?;
    let body = Zeroizing::new(
        response
            .body_mut()
            .with_config()
            .limit(65536)
            .read_to_string()
            .map_err(|_| Blocked)?,
    );
    parse(mode, &body)
}
pub struct Auth {
    #[cfg(test)]
    pub(crate) responses: std::collections::VecDeque<Result<Tokens, Failure>>,
    #[cfg(test)]
    pub(crate) saved: Option<Secret>,
    pub store: Store,
    path: PathBuf,
    pending: Option<Receiver<Result<Tokens, Failure>>>,
    pub blocked: bool,
}
impl Auth {
    pub fn new(id: String, local: PathBuf) -> Self {
        let path = local.join(&id).join("auth-state.json");
        let blocked = path.try_exists().unwrap_or(true);
        Self {
            #[cfg(test)]
            responses: Default::default(),
            #[cfg(test)]
            saved: None,
            store: Store(id),
            path,
            pending: None,
            blocked,
        }
    }
    fn mark(&mut self, refresh: bool) -> Result<(), Failure> {
        if refresh && self.blocked {
            return Err(Blocked);
        }
        self.blocked = true;
        let write = || -> std::io::Result<()> {
            fs::create_dir_all(self.path.parent().unwrap())?;
            let mut f = fs::File::create(&self.path)?;
            f.write_all(br#"{"refresh_in_flight":true,"refresh_blocked":true}"#)?;
            f.sync_all()
        };
        write().map_err(|_| Blocked)
    }
    pub(crate) fn refresh_token(&self) -> Result<Option<Secret>, Failure> {
        #[cfg(test)]
        let result = self
            .saved
            .as_ref()
            .map(|s| Secret::parse(s.0.as_bytes()))
            .transpose();
        #[cfg(not(test))]
        let result = self.store.read();
        result.map_err(|_| Blocked)
    }
    pub fn start(&mut self, mode: ControlMode, grant: Grant) -> Result<(), Failure> {
        let refresh = matches!(grant, Grant::Refresh(..));
        #[cfg(test)]
        if let Some(response) = self.responses.pop_front() {
            assert!(refresh);
            return self.launch(true, move |_| response);
        }
        let replacing_blocked = self.blocked && !refresh;
        self.launch(refresh, move |id| {
            exchange(id, mode, grant).map_err(|err| if replacing_blocked { Blocked } else { err })
        })
    }
    fn launch(
        &mut self,
        refresh: bool,
        request: impl FnOnce(String) -> Result<Tokens, Failure> + Send + 'static,
    ) -> Result<(), Failure> {
        self.mark(refresh)?;
        let (tx, rx) = mpsc::channel();
        let id = self.store.0.clone();
        self.pending = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(request(id));
        });
        Ok(())
    }
    fn complete(
        &mut self,
        result: Result<Tokens, Failure>,
        save: impl FnOnce(&Store, &Secret) -> bool,
    ) -> Result<Tokens, Failure> {
        match &result {
            Ok(t) if !save(&self.store, &t.refresh) => return Err(Blocked),
            Err(Blocked) => return Err(Blocked),
            Ok(..) | Err(Retry) => {}
        }
        fs::remove_file(&self.path).map_err(|_| Blocked)?;
        self.blocked = false;
        result
    }
    pub fn poll(&mut self, wait: Duration) -> Option<Result<Tokens, Failure>> {
        let result = match self.pending.as_ref()?.recv_timeout(wait) {
            Ok(r) => r,
            Err(mpsc::RecvTimeoutError::Timeout) => return None,
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(Blocked),
        };
        self.pending = None;
        #[cfg(test)]
        {
            let mut saved = None;
            let result = self.complete(result, |_, s| {
                saved = Secret::parse(s.0.as_bytes()).ok();
                saved.is_some()
            });
            if saved.is_some() {
                self.saved = saved;
            }
            Some(result)
        }
        #[cfg(not(test))]
        Some(self.complete(result, Store::save))
    }
    pub fn discard(&mut self) {
        self.pending = None;
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
}
#[cfg(test)]
pub(crate) fn pending_save(a: &mut Auth, wait: Receiver<()>) {
    a.launch(true, move |_| {
        wait.recv_timeout(Duration::from_secs(2)).unwrap();
        parse(ControlMode::Rpc, tests::RESPONSE)
    })
    .unwrap();
}
#[cfg(test)]
pub(crate) fn offline_then_success(a: &mut Auth) {
    a.saved = Some(Secret::parse(b"original").unwrap());
    for code in [11001, 10061] {
        a.responses.push_back(Err(ExchangePhase::default()
            .classify(ureq::Error::Io(std::io::Error::from_raw_os_error(code)))));
    }
    a.responses
        .push_back(parse(ControlMode::Rpc, tests::RESPONSE));
}
#[cfg(test)]
mod tests {
    use super::*;
    pub(super) const RESPONSE: &str = r#"{"access_token":"mock","refresh_token":"rotated","scope":"rpc.voice.write rpc rpc.voice.read extra","expires_in":700}"#;
    #[test]
    fn bdd18_failed_http_and_stale_generation() {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
        let mut a = Auth::new("42".into(), dir.path().into());
        a.launch(true, |_| {
            parse(ControlMode::Rpc, r#"{"message":"secret-do-not-log"}"#)
        })
        .unwrap();
        assert_eq!(a.poll(Duration::from_secs(2)).unwrap().err(), Some(Blocked));
        let checkpoint = fs::read_to_string(&a.path).unwrap();
        assert!(!checkpoint.contains("secret-do-not-log"));
        assert!(Auth::new("42".into(), dir.path().into()).blocked);
        assert!(!Auth::new("43".into(), dir.path().into()).blocked);
        a.launch(false, |_| parse(ControlMode::Rpc, RESPONSE))
            .unwrap();
        a.discard();
        assert!(a.poll(Duration::ZERO).is_none());
        assert!(a.blocked)
    }
    #[test]
    fn bdd16_save_failure() {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
        let mut a = Auth::new("1".into(), dir.path().into());
        a.mark(true).unwrap();
        assert!(
            a.complete(parse(ControlMode::Rpc, RESPONSE), |_, _| false)
                .is_err()
        );
        assert!(a.mark(true).is_err());
        assert!(Auth::new("1".into(), dir.path().into()).blocked)
    }
    #[test]
    fn bdd27_recover() {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
        let mut a = Auth::new("1".into(), dir.path().into());
        let phase = ExchangePhase::default();
        for error in [
            ureq::Error::Io(std::io::Error::from_raw_os_error(11001)),
            ureq::Error::Io(std::io::ErrorKind::Other.into()),
            ureq::Error::HostNotFound,
            ureq::Error::ConnectionFailed,
            ureq::Error::StatusCode(503),
            ureq::Error::StatusCode(429),
        ] {
            a.mark(true).unwrap();
            assert_eq!(
                a.complete(Err(phase.classify(error)), |_, _| panic!())
                    .err(),
                Some(Retry)
            );
            assert!(!a.blocked)
        }
        a.mark(true).unwrap();
        assert!(
            a.complete(parse(ControlMode::Rpc, RESPONSE), |_, s| s.0.as_str()
                == "rotated")
                .is_ok()
        );
        phase.0.store(true, Ordering::Release);
        assert_eq!(
            phase.classify(ureq::Error::Io(std::io::ErrorKind::Other.into())),
            Blocked
        );
        for status in [400, 401] {
            assert_eq!(phase.classify(ureq::Error::StatusCode(status)), Blocked)
        }
        assert_eq!(
            phase.classify(ureq::Error::Timeout(ureq::Timeout::RecvResponse)),
            Blocked
        );
        assert!(!covers(
            ControlMode::Rpc,
            &Value::String("rpc rpc.voice.read".into())
        ))
    }
}
