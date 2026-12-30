use crate::settings_ui;
use dictation_discord_mute::i18n::{Lang, Text, copy_utf16_bounded, system_lang};
use dictation_discord_mute::{logging::Status, wide};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};
use std::{
    ptr::{null, null_mut},
    sync::{
        Mutex, OnceLock,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::Duration,
};
use windows_sys::Win32::System::Com::*;
use windows_sys::{
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};
pub enum Menu {
    Pause,
    Config,
    Reload(u64),
    Log,
    Login,
    Exit,
    Wake,
}
static TX: OnceLock<Sender<Menu>> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Recording,
    Authorizing,
    Applying,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyState {
    Idle,
    Pending {
        generation: u64,
        reason: Reason,
    },
    Applied {
        generation: u64,
    },
    Failed {
        generation: u64,
        message: &'static str,
    },
}
impl ApplyState {
    fn generation(self) -> u64 {
        match self {
            Self::Idle => 0,
            Self::Pending { generation, .. }
            | Self::Applied { generation }
            | Self::Failed { generation, .. } => generation,
        }
    }
    pub fn pending(self) -> bool {
        matches!(self, Self::Pending { .. })
    }
    fn update(&mut self, next: Self) -> bool {
        if !self.pending() || self.generation() != next.generation() {
            return false;
        }
        *self = next;
        true
    }
}
#[derive(Clone, Copy)]
pub struct Snapshot {
    pub status: Status,
    paused: bool,
    pub warning: bool,
    pub authorizing: bool,
    pub login_pending: bool,
    pub apply: ApplyState,
    pub recovery: Option<Text>,
}
static STATE: Mutex<Snapshot> = Mutex::new(Snapshot {
    status: Status::Starting,
    paused: false,
    warning: false,
    authorizing: false,
    login_pending: false,
    apply: ApplyState::Idle,
    recovery: None,
});
pub fn snapshot() -> Snapshot {
    *STATE.lock().unwrap()
}
pub fn reload() {
    let mut state = STATE.lock().unwrap();
    if state.apply.pending() {
        return;
    }
    let generation = state.apply.generation() + 1;
    state.apply = ApplyState::Pending {
        generation,
        reason: Reason::Applying,
    };
    send(Menu::Reload(generation));
}
pub fn publish(next: ApplyState, recovery: Option<Text>) {
    let mut state = STATE.lock().unwrap();
    if state.apply.update(next) {
        state.recovery = recovery;
        INVALID.store(matches!(next, ApplyState::Failed { .. }), Ordering::Release);
    }
}
static TASKBAR: OnceLock<u32> = OnceLock::new();
static SHOW: OnceLock<u32> = OnceLock::new();
const CALLBACK: u32 = WM_APP + 1;
pub fn status(status: Status, paused: bool, warning: bool, authorizing: bool, login_pending: bool) {
    let mut state = STATE.lock().unwrap();
    *state = Snapshot {
        status,
        paused,
        warning,
        authorizing,
        login_pending,
        ..*state
    };
}
pub fn send(m: Menu) {
    let exiting = matches!(m, Menu::Exit);
    let _ = TX.get().unwrap().send(m);
    if exiting {
        settings_ui::shutdown();
    }
}
pub fn tr(ja: &'static str, en: &'static str) -> &'static str {
    match system_lang() {
        Lang::Ja => ja,
        Lang::En => en,
    }
}
fn open_message() -> u32 {
    unsafe { RegisterWindowMessageW(w!("DictationDiscordMuteOpenSettings")) }
}
pub fn show_existing() {
    unsafe {
        let msg = open_message();
        let hwnd = FindWindowW(w!("DictationDiscordMute"), null());
        if hwnd.is_null() {
            message(tr("すでに起動しています。", "Already running."));
        } else if msg != 0 {
            PostMessageW(hwnd, msg, 0, 0);
        }
    }
}
fn notify(hwnd: HWND, op: u32, s: Status) -> bool {
    use Status::*;
    let mut pixels = [0u32; 256];
    for i in 0..256 {
        let x = i % 16;
        let y = i / 16;
        let r = (x - 7i32).pow(2) + (y - 7).pow(2);
        pixels[i as usize] = match s {
            Paused if (3..13).contains(&y) && matches!(x,3..=5|9..=11) => 0xff64acff,
            Ready if r < 46 => 0xff32ca86,
            Muted if (30..54).contains(&r) || (x + y - 14).abs() < 2 => 0xffff5151,
            Ready | Muted | Paused => 0,
            _ if (x - 7).abs() <= y / 2 && y < 15 => 0xffffb830,
            _ => 0,
        }
    }
    unsafe {
        let icon = CreateIcon(
            null_mut(),
            16,
            16,
            1,
            32,
            [255u8; 32].as_ptr(),
            pixels.as_ptr().cast(),
        );
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE,
            uCallbackMessage: CALLBACK,
            hIcon: icon,
            ..Default::default()
        };
        copy_utf16_bounded(&mut data.szTip, &system_lang().tooltip(s));
        let ok = Shell_NotifyIconW(op, &data);
        DestroyIcon(icon);
        ok != 0
    }
}
fn popup(hwnd: HWND) {
    let state = snapshot();
    let lang = system_lang();
    unsafe {
        let menu = CreatePopupMenu();
        for (id, text) in [
            lang.status(state.status),
            lang.text(if state.paused {
                Text::Resume
            } else {
                Text::Pause
            }),
            tr("設定...", "Settings..."),
            lang.text(Text::Reload),
            lang.text(Text::OpenLog),
            lang.text(Text::Login),
            lang.text(Text::OpenConfig),
            lang.text(Text::Exit),
        ]
        .iter()
        .enumerate()
        {
            let flags = if id == 0
                || (matches!(id, 3 | 5) && state.apply.pending())
                || (id == 5
                    && (state.login_pending
                        || state.recovery.is_some()
                        || state.status == Status::Setup))
            {
                MF_GRAYED
            } else {
                MF_STRING
            };
            AppendMenuW(menu, flags, id, wide(text).as_ptr());
        }
        if state.warning {
            AppendMenuW(menu, MF_GRAYED, 8, wide(lang.text(Text::Warning)).as_ptr());
        }
        let mut pt = POINT::default();
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        match choice {
            1 => send(Menu::Pause),
            2 => settings_ui::show(),
            3 => reload(),
            4 => send(Menu::Log),
            5 => send(Menu::Login),
            6 => send(Menu::Config),
            7 => send(Menu::Exit),
            _ => {}
        }
    }
}
pub fn message(text: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(text).as_ptr(),
            w!("Dictation Discord Mute"),
            MB_OK | MB_ICONWARNING,
        );
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        CALLBACK if lp as u32 == WM_LBUTTONDBLCLK => settings_ui::show(),
        m if m != 0 && Some(&m) == SHOW.get() => settings_ui::show(),
        CALLBACK if lp as u32 == WM_RBUTTONUP => popup(hwnd),
        WM_POWERBROADCAST if wp as u32 == PBT_APMRESUMEAUTOMATIC => send(Menu::Wake),
        WM_QUERYENDSESSION => return 1,
        WM_ENDSESSION => end_session(wp),
        WM_CLOSE => send(Menu::Exit),
        m if m != 0 && Some(&m) == TASKBAR.get() => unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        },
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    0
}
static ENDING: AtomicBool = AtomicBool::new(false);
static FINISHED: AtomicBool = AtomicBool::new(false);
static INVALID: AtomicBool = AtomicBool::new(false);
pub fn end_session(wp: usize) {
    if wp == 0 || ENDING.swap(true, Ordering::AcqRel) {
        return;
    }
    let deadline = Instant::now() + Duration::from_millis(4500);
    send(Menu::Exit);
    while !FINISHED.load(Ordering::Acquire) && Instant::now() < deadline {
        thread::sleep(
            deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(50)),
        );
    }
}
pub fn finish() {
    FINISHED.store(true, Ordering::Release)
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
pub fn start(
    path: PathBuf,
    local: PathBuf,
    recovery: Option<Text>,
    setup: bool,
    probe: bool,
) -> (Receiver<Menu>, thread::JoinHandle<()>) {
    STATE.lock().unwrap().recovery = recovery;
    let (tx, rx) = mpsc::channel();
    TX.set(tx).unwrap();
    let handle = thread::spawn(move || unsafe {
        let _sta = matches!(
            CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32),
            S_OK | S_FALSE
        )
        .then(|| Apartment);
        if !probe {
            SHOW.set(open_message()).unwrap();
            settings_ui::init(path, local);
        }
        let instance = GetModuleHandleW(null());
        let class = w!("DictationDiscordMute");
        TASKBAR
            .set(RegisterWindowMessageW(w!("TaskbarCreated")))
            .unwrap();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class,
            class,
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            message(tr(
                "トレイの初期化に失敗しました",
                "Could not initialize the tray.",
            ));
            send(Menu::Exit);
            return;
        }
        if !probe && (setup || recovery.is_some()) {
            settings_ui::show();
        }
        let mut last = None;
        let mut msg = MSG::default();
        while !FINISHED.load(Ordering::Acquire) {
            if INVALID.swap(false, Ordering::AcqRel) {
                let mut data = NOTIFYICONDATAW {
                    cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd,
                    uID: 1,
                    uFlags: NIF_INFO,
                    dwInfoFlags: NIIF_WARNING,
                    ..Default::default()
                };
                if let ApplyState::Failed { message, .. } = snapshot().apply {
                    copy_utf16_bounded(&mut data.szInfo, message);
                    Shell_NotifyIconW(NIM_MODIFY, &data);
                }
            }
            settings_ui::reap();
            let s = snapshot().status;
            let add = GetWindowLongPtrW(hwnd, GWLP_USERDATA) == 0;
            if add || last != Some(s) {
                let ok = notify(hwnd, if add { NIM_ADD } else { NIM_MODIFY }, s);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, ok as isize);
                last = Some(s)
            }
            MsgWaitForMultipleObjects(0, null(), 0, 250, QS_ALLINPUT);
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                let settings = settings_ui::hwnd();
                if !settings.is_null() && IsDialogMessageW(settings, &raw mut msg) != 0 {
                    continue;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        settings_ui::close();
        notify(hwnd, NIM_DELETE, Status::Starting);
        DestroyWindow(hwnd);
    });
    (rx, handle)
}

#[test]
fn bdd26_query_cancel_and_commit() {
    let (tx, rx) = mpsc::channel();
    TX.set(tx).unwrap();
    unsafe {
        assert_eq!(proc(null_mut(), WM_QUERYENDSESSION, 0, 0), 1);
        assert_eq!(proc(null_mut(), WM_ENDSESSION, 0, 0), 0);
        assert!(rx.try_recv().is_err());
        finish();
        proc(null_mut(), WM_ENDSESSION, 1, 0);
        assert!(matches!(rx.try_recv(), Ok(Menu::Exit)));
        end_session(1);
        assert!(rx.try_recv().is_err());
    }
}

#[test]
fn stale_and_duplicate_results_cannot_replace_latest_apply() {
    let mut state = ApplyState::Pending {
        generation: 2,
        reason: Reason::Authorizing,
    };
    assert!(!state.update(ApplyState::Applied { generation: 1 }));
    assert!(state.pending());
    assert!(state.update(ApplyState::Failed {
        generation: 2,
        message: "test"
    }));
    assert!(!state.pending());
    assert!(!state.update(ApplyState::Applied { generation: 2 }));
}
