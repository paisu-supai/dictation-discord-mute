use dictation_discord_mute::{
    config::executable,
    state::DetectorEvent::*,
    wasapi::{Change::*, Origin::*, *},
};
use std::time::{Duration, Instant};

fn key(device: &str, id: &str) -> Key {
    Key(device.into(), id.into())
}
fn session(origin: Origin, on: bool) -> Change {
    Session(key("mic", "a"), origin, on)
}

#[test]
fn cold_active_needs_an_inactive_edge() {
    let mut t = WasapiTracker::default();
    assert_eq!(t.batch([session(Cold, true), session(State, true)]), None);
    assert_eq!(t.batch([session(State, false)]), None);
    assert_eq!(t.batch([session(State, true)]), Some(Started));
}
#[test]
fn creation_wins_in_both_orders() {
    for order in [[Cold, Created], [Created, Cold]] {
        let mut t = WasapiTracker::default();
        assert_eq!(t.batch(order.map(|o| session(o, true))), Some(Started));
        assert_eq!(t.batch([session(Created, true)]), None);
        assert_eq!(t.batch([session(State, false)]), Some(Stopped));
    }
}
#[test]
fn last_session_on_last_microphone_controls_release() {
    let mut t = WasapiTracker::default();
    assert_eq!(
        t.batch([
            session(Created, true),
            Session(key("mic", "b"), Created, true),
            Session(key("usb", "a"), Created, true)
        ]),
        Some(Started)
    );
    assert_eq!(
        t.batch([session(State, false), DeviceRemoved("mic".into())]),
        None
    );
    assert_eq!(t.batch([DeviceRemoved("usb".into())]), Some(Stopped));
}
#[test]
fn process_exit_removes_only_its_session_and_ignores_late_state() {
    let mut t = WasapiTracker::default();
    t.batch([session(Created, true)]);
    assert_eq!(
        t.batch([Removed(key("mic", "a")), session(State, true)]),
        Some(Stopped)
    );
}
#[test]
fn fold_transient_and_restart() {
    let mut t = WasapiTracker::default();
    assert_eq!(
        t.batch([session(Created, true), session(State, false)]),
        None
    );
    assert_eq!(t.batch([session(State, true)]), Some(Started));
    assert_eq!(
        t.batch([session(State, false), session(State, true)]),
        Some(Restarted)
    );
}
#[test]
fn resync_keeps_cold_sessions_suppressed_until_inactive() {
    let mut t = WasapiTracker::default();
    assert_eq!(t.batch([session(Cold, true)]), None);
    assert_eq!(t.resync([session(Resync, true)]), None);
    assert_eq!(t.resync([session(Resync, true)]), None);
    assert_eq!(t.batch([session(State, true)]), None);
    assert_eq!(t.batch([session(State, false)]), None);
    assert_eq!(t.batch([session(State, true)]), Some(Started));
}
#[test]
fn resync_forgets_missing_or_inactive_sessions_and_counts_new_ones() {
    for snapshot in [vec![], vec![session(Resync, false)]] {
        let mut t = WasapiTracker::default();
        t.batch([session(Cold, true)]);
        assert_eq!(t.resync(snapshot), None);
        assert_eq!(t.resync([session(Resync, true)]), Some(Started));
    }
    let mut t = WasapiTracker::default();
    t.batch([session(Cold, true)]);
    let snapshot = || {
        [
            session(Resync, true),
            Session(key("usb", "a"), Resync, true),
        ]
    };
    assert_eq!(t.resync(snapshot()), Some(Started));
    assert_eq!(t.resync(snapshot()), None);
    assert_eq!(t.resync([session(Resync, true)]), Some(Stopped));
}
#[test]
fn monitor_outage_is_bounded_across_retries_and_resets_after_recovery() {
    let mut report = RecordingReport::default();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    assert_eq!(report.update(start, Some(true)), Some(Started));
    for ms in [0, 500, 1000, 2000, 2999] {
        report.hold(at(ms));
        assert_eq!(report.update(at(ms), None), None);
    }
    assert_eq!(report.update(at(3000), None), Some(Stopped));
    assert_eq!(report.update(at(4000), None), None);
    assert_eq!(report.update(at(5000), Some(true)), Some(Started));
    assert_eq!(report.update(at(6000), None), None);
    assert_eq!(report.update(at(9001), None), Some(Stopped));
}
#[test]
fn inactive_recovery_after_outage_deadline_stops_immediately() {
    let mut report = RecordingReport::default();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    assert_eq!(report.update(start, Some(true)), Some(Started));
    assert_eq!(report.update(start, None), None);
    assert_eq!(report.update(at(2900), None), None);
    assert_eq!(report.update(at(3100), Some(false)), Some(Stopped));
}
#[test]
fn held_stop_becomes_one_restart_across_batches_or_rebuild() {
    for rebuild in [false, true] {
        let mut report = RecordingReport::default();
        let mut t = WasapiTracker::default();
        let now = Instant::now();
        t.batch([session(Created, true)]);
        assert_eq!(report.update(now, Some(t.recording())), Some(Started));
        report.hold(now);
        report.observe(t.batch([session(State, false)]));
        assert_eq!(report.update(now, Some(t.recording())), None);
        if rebuild {
            assert_eq!(report.update(now, None), None);
            report.observe(t.resync([session(Resync, true)]));
        } else {
            report.observe(t.batch([session(State, true)]));
        }
        let later = now + Duration::from_secs(1);
        assert_eq!(report.update(later, Some(t.recording())), Some(Restarted));
        assert_eq!(report.update(later, Some(t.recording())), None);
    }
}
#[test]
fn empty_endpoints_preserve_a_stop_until_recovery_or_deadline() {
    let mut report = RecordingReport::default();
    let now = Instant::now();
    assert_eq!(report.update(now, Some(true)), Some(Started));
    report.observe(Some(Stopped));
    assert_eq!(report.update(now, None), None);
    let later = now + Duration::from_secs(2);
    assert_eq!(report.update(later, Some(true)), Some(Restarted));
    report.observe(Some(Stopped));
    assert_eq!(report.update(later, None), None);
    assert_eq!(
        report.update(later + Duration::from_secs(3), None),
        Some(Stopped)
    );
}
#[test]
fn only_single_process_non_system_targets_match() {
    let names = [executable("DiCtAtE").unwrap()];
    assert!(matches_process(&names, "DICTATE.EXE", false, false));
    assert!(!matches_process(&names, "other.exe", false, false));
    assert!(!matches_process(&names, "dictate.exe", true, false));
    assert!(!matches_process(&names, "dictate.exe", false, true));
}
