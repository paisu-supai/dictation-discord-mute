use dictation_discord_mute::{
    config::executable,
    state::DetectorEvent::*,
    wasapi::{Change::*, Origin::*, *},
};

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
fn resume_counts_active_sessions() {
    let mut t = WasapiTracker::default();
    assert_eq!(t.batch([session(Cold, true)]), None);
    assert_eq!(t.batch([session(Resync, true)]), Some(Started));
}
#[test]
fn only_single_process_non_system_targets_match() {
    let names = [executable("DiCtAtE").unwrap()];
    assert!(matches_process(&names, "DICTATE.EXE", false, false));
    assert!(!matches_process(&names, "other.exe", false, false));
    assert!(!matches_process(&names, "dictate.exe", true, false));
    assert!(!matches_process(&names, "dictate.exe", false, true));
}
