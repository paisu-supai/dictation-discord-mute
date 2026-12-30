use AudioState::*;
use DiscordVoiceState::*;
use Event::*;
use MuteOwnership as O;
use dictation_discord_mute::{config::ControlMode::*, state::*};
fn voice(audio: AudioState) -> DiscordVoiceState {
    InCall {
        session: VoiceSession {
            channel_id: "x".into(),
            connection_epoch: 1,
            call_epoch: 1,
        },
        audio,
    }
}
fn observed(a: AudioState) -> Event {
    Discord(1, Update::Voice(voice(a)))
}
fn ack(ok: bool) -> Event {
    Discord(1, Update::Result(RequestId(1), ok))
}
fn set(id: u64, on: bool) -> Option<Action> {
    Some(Action::SetMute(RequestId(id), on))
}
fn start() -> Controller {
    let mut c = Controller::new(Rpc, 100);
    assert_eq!(c.step(0, observed(Unmuted)), None);
    assert_eq!(c.step(1, Recording(true)), set(1, true));
    c
}
fn owned() -> Controller {
    let mut c = start();
    assert_eq!(c.step(2, ack(true)), None);
    assert_eq!(c.step(3, observed(Muted)), None);
    assert!(matches!(c.ownership, O::Owned { .. }));
    c
}
fn pending() -> Controller {
    let mut c = owned();
    assert_eq!(c.step(4, Recording(false)), None);
    assert!(matches!(c.ownership, O::PendingUnmute { .. }));
    c
}
#[test]
fn bdd02_no_write() {
    for v in [Unknown, NotInCall, voice(Muted), voice(Deafened)] {
        let mut c = Controller::new(Rpc, 100);
        for e in [
            Discord(1, Update::Voice(v)),
            Recording(true),
            Recording(false),
            Tick,
        ] {
            assert_eq!(c.step(100, e), None)
        }
    }
}
#[test]
fn bdd03_early_stop() {
    let mut c = start();
    assert_eq!(c.step(2, Recording(false)), None);
    assert_eq!(c.step(3, ack(true)), None);
    assert_eq!(c.step(4, observed(Muted)), set(2, false));
    assert_eq!(c.step(5, Tick), None)
}
#[test]
fn bdd04_no_ack() {
    for e in [ack(false), Tick] {
        let mut c = start();
        let t = if matches!(e, Tick) { 1600 } else { 5 };
        for ev in [e, observed(Muted), Recording(false), Tick] {
            assert_eq!(c.step(t, ev), None)
        }
        assert_eq!(c.ownership, O::None)
    }
}
#[test]
fn bdd05_manual_remute() {
    let mut c = owned();
    for e in [observed(Unmuted), observed(Muted), Recording(false), Tick] {
        assert_eq!(c.step(6, e), None)
    }
    assert_eq!(c.ownership, O::None)
}
#[test]
fn bdd06_cancel_delay() {
    let mut c = pending();
    assert_eq!(c.step(60, Recording(true)), None);
    assert_eq!(c.step(105, Tick), None);
    assert!(matches!(c.ownership, O::Owned { .. }))
}
#[test]
fn bdd07_call_change() {
    let mut moved = voice(Muted);
    if let InCall { session, .. } = &mut moved {
        session.channel_id = "other".into()
    }
    for v in [voice(Deafened), NotInCall, moved] {
        let mut c = pending();
        assert_eq!(c.step(5, Discord(1, Update::Voice(v))), None);
        assert_eq!(c.step(110, Tick), None);
        assert_eq!(c.ownership, O::None)
    }
}
#[test]
fn bdd08_old_generation() {
    let mut c = start();
    c.step(2, Discord(1, Update::Disconnected));
    let mut v = voice(Unmuted);
    if let InCall { session, .. } = &mut v {
        session.connection_epoch = 2
    }
    assert_eq!(c.step(3, Discord(2, Update::Voice(v))), set(2, true));
    let before = c.ownership.clone();
    for u in [
        Update::Voice(NotInCall),
        Update::Disconnected,
        Update::Snapshot(Unknown),
        Update::Result(RequestId(2), true),
        Update::Result(RequestId(2), false),
    ] {
        assert_eq!(c.step(4, Discord(1, u)), None);
        assert_eq!(c.ownership, before)
    }
}
#[test]
fn bdd09_notification_first() {
    let mut c = start();
    c.step(2, observed(Muted));
    assert!(matches!(c.ownership, O::Acquiring { .. }));
    c.step(3, ack(true));
    assert!(matches!(c.ownership, O::Owned { .. }))
}
#[test]
fn bdd17_no_second_key() {
    let mut c = Controller::new(RpcReadKeybind, 100);
    c.step(0, observed(Unmuted));
    let mut sends = 0;
    let mut r = dictation_discord_mute::discord_rpc::Rpc::new(
        "1".into(),
        RpcReadKeybind,
        tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))
            .unwrap()
            .path()
            .into(),
    );
    for (t, e) in [
        (1, Recording(true)),
        (100, Tick),
        (1600, Tick),
        (1800, observed(Unmuted)),
        (2000, Recording(false)),
    ] {
        if let Some(a) = c.step(t, e) {
            r.action(a, t, || {
                sends += 1;
                true
            })
            .unwrap()
        }
    }
    assert_eq!(sends, 1);
    assert_eq!(c.ownership, O::None)
}
#[test]
fn bdd19_restart_during_release() {
    let mut c = pending();
    assert_eq!(c.step(104, Tick), set(2, false));
    assert_eq!(c.step(105, Recording(true)), None);
    assert_eq!(c.step(106, observed(Unmuted)), set(3, true))
}
#[test]
fn bdd20_restart_during_acquire() {
    let mut c = start();
    for e in [
        Recording(false),
        Recording(true),
        observed(Muted),
        ack(true),
    ] {
        assert_eq!(c.step(2, e), None)
    }
    assert!(matches!(c.ownership, O::Owned { .. }))
}
#[test]
fn bdd21_late_join() {
    let mut c = Controller::new(Rpc, 100);
    assert_eq!(c.step(1, Recording(true)), None);
    assert_eq!(c.step(2, observed(Unmuted)), set(1, true));
    let mut v = voice(Unmuted);
    if let InCall { session, .. } = &mut v {
        session.call_epoch += 1
    }
    assert_eq!(c.step(3, Discord(1, Update::Snapshot(v))), set(2, true))
}
#[test]
fn bdd22_manual_mute_before_failure() {
    let mut c = start();
    for e in [observed(Muted), ack(false), Recording(false), Tick] {
        assert_eq!(c.step(4, e), None)
    }
    assert_eq!(c.ownership, O::None)
}
#[test]
fn bdd26_pause_shutdown() {
    for stop in [|| Pause(true), || Shutdown] {
        let mut c = pending();
        assert_eq!(c.step(6, stop()), set(2, false));
        c.step(2000, Tick);
        assert!(c.warning);
        let mut c = start();
        assert_eq!(c.step(2, stop()), None);
        c.step(3, observed(Muted));
        assert_eq!(c.step(4, ack(true)), set(2, false));
        assert_eq!(c.step(5, observed(Unmuted)), None);
        assert_eq!(c.ownership, O::None)
    }
}
#[test]
fn bdd29_respect_manual() {
    let mut c = owned();
    for e in [observed(Unmuted), Tick, observed(Unmuted), Recording(false)] {
        assert_eq!(c.step(20, e), None)
    }
    assert_eq!(c.step(21, Recording(true)), set(2, true))
}
#[test]
fn resync_requires_same_session() {
    let mut c = owned();
    assert_eq!(
        c.step(10, Discord(1, Update::Conflict)),
        Some(Action::Refresh)
    );
    assert_eq!(c.step(11, Recording(false)), None);
    assert_eq!(c.step(12, Discord(1, Update::Snapshot(NotInCall))), None);
    assert_eq!(c.step(150, Tick), None)
}

#[test]
fn failure_suppression_is_session_scoped_only_for_rpc() {
    for mode in [Rpc, RpcReadKeybind] {
        let mut c = Controller::new(mode, 100);
        c.step(0, observed(Unmuted));
        assert_eq!(c.step(1, Recording(true)), set(1, true));
        assert_eq!(c.step(2, ack(false)), None);
        assert_eq!(c.step(3, observed(Unmuted)), None);
        c.step(4, Discord(1, Update::Disconnected));
        let mut v = voice(Unmuted);
        if let InCall { session, .. } = &mut v {
            session.connection_epoch = 2;
        }
        assert_eq!(
            c.step(5, Discord(2, Update::Voice(v))),
            if mode == Rpc { set(2, true) } else { None }
        );
    }
}

#[test]
fn reload_requires_idle_recording_and_settled_ownership() {
    let mut c = start();
    assert!(!c.idle());
    c.step(2, Recording(false));
    assert!(!c.idle());
    let mut c = owned();
    assert!(!c.idle());
    c.step(4, Recording(false));
    assert!(!c.idle());
    c.step(5, Discord(1, Update::Conflict));
    assert!(!c.idle());
    c.step(6, Discord(1, Update::Snapshot(voice(Muted))));
    c.step(107, Tick);
    assert!(!c.idle());
    c.step(108, observed(Unmuted));
    assert!(c.idle());
    c.step(109, Recording(true));
    c.step(110, Discord(1, Update::Disconnected));
    assert!(!c.idle());
}

#[test]
fn detector_restart_cancels_pending_release_without_a_toggle() {
    let mut c = pending();
    assert_eq!(c.step(50, DetectorEvent::Restarted.into()), None);
    assert!(matches!(c.ownership, O::Owned { .. }));
    assert_eq!(c.step(200, Tick), None);
    assert_eq!(c.step(201, DetectorEvent::Stopped.into()), None);
    assert_eq!(c.step(301, Tick), set(2, false));
}
