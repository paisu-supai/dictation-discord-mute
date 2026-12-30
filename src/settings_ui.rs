use crate::{
    autostart::{self, AutostartStatus},
    detector::LiveProbe,
    tray::{self, ApplyState, Menu, Reason, tr},
};
use dictation_discord_mute::{
    config::{Config, ControlMode, DetectorKind},
    i18n::{Lang, Text, system_lang},
    logging::Status,
    settings_model::{
        CandidateStatus, DetectedCandidate, LiveDetectorState, PRESETS, ProcessInputError,
        add_process,
    },
    wasapi::ProbeMessage,
    wide,
};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    ptr::{null, null_mut},
    rc::Rc,
    sync::{OnceLock, mpsc::TryRecvError},
    thread,
    time::Duration,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{
            DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*, Ole::CF_UNICODETEXT,
        },
        UI::{
            HiDpi::*,
            Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus},
            Shell::ShellExecuteW,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

static PATHS: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
thread_local! {
    static WINDOW: Cell<HWND> = const {Cell::new(null_mut())};
    static RETIRED: RefCell<Vec<LiveProbe>> = const {RefCell::new(Vec::new())};
    static NEXT_TIMER: Cell<usize> = const {Cell::new(2)};
}
const STATUS_TIMER: usize = 1;
const CLASS: *const u16 = w!("DictationDiscordMuteSettings");
const STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
const WIDTH: i32 = 866;
const HEIGHT_SIMPLE: i32 = 474;
const HEIGHT_ADVANCED: i32 = 648;

pub fn init(path: PathBuf, local: PathBuf) {
    PATHS.set((path, local)).unwrap();
    unsafe {
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: CLASS,
            hbrBackground: (COLOR_BTNFACE + 1) as HBRUSH,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..Default::default()
        });
    }
}
pub fn hwnd() -> HWND {
    WINDOW.get()
}
pub fn close() {
    let h = hwnd();
    if !h.is_null() {
        unsafe {
            DestroyWindow(h);
        }
    }
}
pub fn reap() {
    RETIRED.with_borrow_mut(|workers| workers.retain_mut(|p| !p.try_reap()));
}
pub fn shutdown() {
    if let Some(ui) = lookup(hwnd()) {
        ui.shutdown();
    }
}

struct SettingsState(Rc<Ui>);
struct Ui {
    h: HWND,
    destroying: Cell<bool>,
    font: Cell<HFONT>,
    advanced: Cell<bool>,
    config: RefCell<Config>,
    startup: Cell<bool>,
    startup_status: AutostartStatus,
    probe: RefCell<Option<LiveProbe>>,
    live: RefCell<Live>,
    banner: RefCell<String>,
}
impl Drop for Ui {
    fn drop(&mut self) {
        if !self.font.get().is_null() {
            unsafe {
                DeleteObject(self.font.get());
            }
        }
    }
}
fn lookup(h: HWND) -> Option<Rc<Ui>> {
    if h.is_null() {
        return None;
    }
    unsafe {
        let state = GetWindowLongPtrW(h, GWLP_USERDATA) as *const SettingsState;
        state.as_ref().map(|s| s.0.clone())
    }
}
pub fn show() {
    let Some((path, local)) = PATHS.get() else {
        return;
    };
    unsafe {
        let mut h = hwnd();
        if h.is_null() {
            let config = Config::load(path, local).unwrap_or_else(|_| Config::default_for(local));
            let first = if config.detector == DetectorKind::Wasapi
                && config.discord_rpc.client_id.is_empty()
            {
                DETECT
            } else {
                CLIENT
            };
            h = create(config, autostart::status());
            if h.is_null() {
                tray::message(tr("設定画面を開けません。", "Could not open settings."));
                return;
            }
            ShowWindow(h, SW_SHOW);
            SetFocus(GetDlgItem(h, first));
        } else if IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        }
        SetForegroundWindow(h);
    }
}

fn create(config: Config, startup_status: AutostartStatus) -> HWND {
    unsafe {
        let title = if config.discord_rpc.client_id.is_empty() {
            Text::Setup
        } else {
            Text::Settings
        };
        let title = format!("Dictation Discord Mute  |  {}", system_lang().text(title));
        let mut slot = Some(Box::new(SettingsState(Rc::new(Ui {
            h: null_mut(),
            destroying: Cell::new(false),
            font: Cell::new(null_mut()),
            advanced: Cell::new(
                config.detector == DetectorKind::SonioxLog
                    || config.mode == ControlMode::RpcReadKeybind
                    || config.unmute_delay_ms != 100,
            ),
            config: RefCell::new(config),
            startup: Cell::new(false),
            startup_status,
            probe: RefCell::default(),
            live: RefCell::default(),
            banner: RefCell::default(),
        }))));
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            CLASS,
            wide(&title).as_ptr(),
            STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            WIDTH,
            HEIGHT_SIMPLE,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            (&raw mut slot).cast(),
        )
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let params = &*(lp as *const CREATESTRUCTW);
            let slot = &mut *params.lpCreateParams.cast::<Option<Box<SettingsState>>>();
            let Some(mut state) = slot.take() else {
                return 0;
            };
            Rc::get_mut(&mut state.0).unwrap().h = h;
            let ptr = Box::into_raw(state);
            SetLastError(0);
            if SetWindowLongPtrW(h, GWLP_USERDATA, ptr as isize) == 0 && GetLastError() != 0 {
                drop(Box::from_raw(ptr));
                return 0;
            }
            WINDOW.set(h);
            return 1;
        }
        if msg == WM_NCDESTROY {
            let ptr = SetWindowLongPtrW(h, GWLP_USERDATA, 0) as *mut SettingsState;
            if !ptr.is_null() {
                WINDOW.set(null_mut());
                let state = Box::from_raw(ptr);
                state.0.shutdown();
            }
            return DefWindowProcW(h, msg, wp, lp);
        }
        let Some(ui) = lookup(h) else {
            return DefWindowProcW(h, msg, wp, lp);
        };
        match msg {
            WM_QUERYENDSESSION => return 1,
            WM_ENDSESSION => tray::end_session(wp),
            WM_DESTROY => ui.shutdown(),
            WM_CLOSE => {
                DestroyWindow(h);
            }
            WM_CREATE => {
                if !ui.build() {
                    return -1;
                }
            }
            WM_DPICHANGED => ui.layout(wp as u16 as u32, Some(*(lp as *const RECT))),
            WM_TIMER if !ui.destroying.get() => {
                if wp == STATUS_TIMER {
                    ui.status()
                } else {
                    ui.tick(wp)
                }
            }
            WM_COMMAND if !ui.destroying.get() && wp >> 16 == BN_CLICKED as usize => {
                ui.command(wp as u16 as i32);
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        0
    }
}

const BAR: i32 = 10;
const WASAPI: i32 = 11;
const SONIOX: i32 = 12;
const WATCH: i32 = 13;
const REMOVE: i32 = 14;
const EXE: i32 = 15;
const ADD: i32 = 16;
const PRESET: i32 = 17;
const DETECT: i32 = 21;
const CANDIDATES: i32 = 22;
const SELECT: i32 = 23;
const LOG: i32 = 24;
const POLL: i32 = 25;
const PORTAL: i32 = 26;
const COPY: i32 = 27;
const CLIENT: i32 = 28;
const RPC: i32 = 29;
const KEY_MODE: i32 = 30;
const KEY: i32 = 31;
const WARNING: i32 = 32;
const DELAY: i32 = 33;
const STARTUP: i32 = 34;
const SAVE: i32 = 35;
const LOGIN: i32 = 36;
const CLOSE: i32 = 37;
const GUIDE: i32 = 38;
const ADVANCED: i32 = 39;
const STARTUP_NOTE: i32 = 40;
const LOG_LABEL: i32 = 41;
const POLL_LABEL: i32 = 42;
const DELAY_LABEL: i32 = 43;
const LABEL: i32 = 100;
const DETAILS: [i32; 12] = [
    WASAPI,
    SONIOX,
    LOG_LABEL,
    LOG,
    POLL_LABEL,
    POLL,
    RPC,
    KEY_MODE,
    KEY,
    WARNING,
    DELAY_LABEL,
    DELAY,
];

struct Control(i32, &'static str, &'static str, u32, [i32; 4]);
fn client_height(advanced: bool) -> i32 {
    if advanced {
        HEIGHT_ADVANCED
    } else {
        HEIGHT_SIMPLE
    }
}
fn controls(lang: Lang, advanced: bool) -> Vec<Control> {
    let footer = client_height(advanced) - 42;
    let tr = |ja, en| if lang == Lang::Ja { ja } else { en };
    let t = |key| lang.text(key);
    let button = WS_TABSTOP;
    let radio = BS_AUTORADIOBUTTON as u32;
    let edit = WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32;
    let list = WS_TABSTOP | WS_BORDER | WS_VSCROLL | LBS_NOINTEGRALHEIGHT as u32;
    vec![
        Control(BAR, "STATIC", "", 0, [16, 6, 834, 54]),
        Control(LABEL, "STATIC", t(Text::ChooseApp), 0, [16, 60, 414, 20]),
        Control(
            LABEL + 1,
            "STATIC",
            t(Text::Instructions),
            0,
            [16, 82, 414, 20],
        ),
        Control(
            DETECT,
            "BUTTON",
            t(Text::Detect),
            button,
            [16, 106, 196, 27],
        ),
        Control(CANDIDATES, "LISTBOX", "", list, [16, 137, 414, 80]),
        Control(
            SELECT,
            "BUTTON",
            tr("選択を追加", "Add selected"),
            button,
            [270, 221, 160, 27],
        ),
        Control(
            LABEL + 2,
            "STATIC",
            t(Text::WatchProcesses),
            0,
            [16, 250, 414, 20],
        ),
        Control(WATCH, "LISTBOX", "", list, [16, 272, 318, 52]),
        Control(
            REMOVE,
            "BUTTON",
            t(Text::Remove),
            button,
            [340, 272, 90, 27],
        ),
        Control(PRESET, "BUTTON", PRESETS[0], button, [16, 330, 204, 26]),
        Control(
            PRESET + 1,
            "BUTTON",
            PRESETS[1],
            button,
            [226, 330, 204, 26],
        ),
        Control(PRESET + 2, "BUTTON", PRESETS[2], button, [16, 360, 204, 26]),
        Control(
            PRESET + 3,
            "BUTTON",
            PRESETS[3],
            button,
            [226, 360, 204, 26],
        ),
        Control(
            LABEL + 3,
            "STATIC",
            t(Text::Executable),
            0,
            [16, 396, 112, 22],
        ),
        Control(EXE, "EDIT", "", edit, [132, 392, 202, 26]),
        Control(ADD, "BUTTON", t(Text::Add), button, [340, 392, 90, 27]),
        Control(
            LABEL + 4,
            "STATIC",
            t(Text::ConnectDiscord),
            0,
            [446, 60, 404, 20],
        ),
        Control(
            LABEL + 5,
            "STATIC",
            t(Text::CreateApp),
            0,
            [446, 82, 404, 38],
        ),
        Control(
            LABEL + 6,
            "STATIC",
            t(Text::PublicClient),
            0,
            [446, 120, 404, 36],
        ),
        Control(
            LABEL + 7,
            "STATIC",
            t(Text::Redirects),
            0,
            [446, 156, 404, 36],
        ),
        Control(
            LABEL + 8,
            "STATIC",
            t(Text::PasteId),
            0,
            [446, 192, 404, 36],
        ),
        Control(
            PORTAL,
            "BUTTON",
            t(Text::Portal),
            button,
            [446, 230, 404, 26],
        ),
        Control(
            COPY,
            "BUTTON",
            tr("https://127.0.0.1 をコピー", "Copy https://127.0.0.1"),
            button,
            [446, 260, 404, 26],
        ),
        Control(GUIDE, "BUTTON", t(Text::Guide), button, [446, 290, 404, 26]),
        Control(
            LABEL + 9,
            "STATIC",
            t(Text::ClientId),
            0,
            [446, 320, 404, 20],
        ),
        Control(CLIENT, "EDIT", "", edit, [446, 341, 404, 25]),
        Control(
            STARTUP,
            "BUTTON",
            t(Text::Autostart),
            button | BS_AUTOCHECKBOX as u32,
            [446, 369, 404, 22],
        ),
        Control(STARTUP_NOTE, "STATIC", "", 0, [446, 392, 404, 38]),
        Control(
            WASAPI,
            "BUTTON",
            tr("WASAPI（汎用・推奨）", "WASAPI (recommended)"),
            button | radio | WS_GROUP,
            [16, 436, 220, 24],
        ),
        Control(
            SONIOX,
            "BUTTON",
            tr("Soniox ログ監視", "Soniox log"),
            radio,
            [242, 436, 188, 24],
        ),
        Control(
            LOG_LABEL,
            "STATIC",
            tr(
                "Soniox ログのパス（空欄なら既定）",
                "Soniox log path (blank for default)",
            ),
            WS_GROUP,
            [16, 470, 414, 21],
        ),
        Control(LOG, "EDIT", "", edit, [16, 494, 414, 26]),
        Control(
            POLL_LABEL,
            "STATIC",
            tr("監視間隔（10～500 ミリ秒）", "Poll interval (10–500 ms)"),
            0,
            [16, 540, 280, 22],
        ),
        Control(POLL, "EDIT", "", edit, [320, 536, 110, 26]),
        Control(
            RPC,
            "BUTTON",
            tr("RPC 直接制御（推奨）", "RPC direct control (recommended)"),
            button | radio | WS_GROUP,
            [446, 436, 404, 24],
        ),
        Control(
            KEY_MODE,
            "BUTTON",
            tr("RPC 読み取り＋キーバインド", "Read RPC and send a key"),
            radio,
            [446, 468, 296, 24],
        ),
        Control(
            KEY,
            "COMBOBOX",
            "",
            button | WS_GROUP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
            [748, 466, 102, 220],
        ),
        Control(
            WARNING,
            "STATIC",
            tr(
                "Discord のミュート切替にも同じキーを設定してください。他のアプリへの誤入力を避けるには F13～F24 を推奨します。",
                "Set the same Toggle Mute key in Discord. Use F13–F24 to reduce accidental input in other apps.",
            ),
            0,
            [446, 500, 404, 58],
        ),
        Control(
            DELAY_LABEL,
            "STATIC",
            t(Text::Delay),
            0,
            [446, 568, 296, 22],
        ),
        Control(DELAY, "EDIT", "", edit, [748, 564, 102, 26]),
        Control(
            ADVANCED,
            "BUTTON",
            t(if advanced {
                Text::HideAdvanced
            } else {
                Text::ShowAdvanced
            }),
            button,
            [16, footer, 240, 30],
        ),
        Control(
            SAVE,
            "BUTTON",
            t(Text::Connect),
            button | BS_DEFPUSHBUTTON as u32,
            [334, footer, 184, 30],
        ),
        Control(
            LOGIN,
            "BUTTON",
            t(Text::Login),
            button,
            [526, footer, 184, 30],
        ),
        Control(
            CLOSE,
            "BUTTON",
            t(Text::Close),
            button,
            [718, footer, 132, 30],
        ),
    ]
}

impl Ui {
    fn item(&self, id: i32) -> HWND {
        unsafe { GetDlgItem(self.h, id) }
    }
    fn send(&self, id: i32, msg: u32, w: usize, l: isize) -> isize {
        unsafe { SendMessageW(self.item(id), msg, w, l) }
    }
    fn set(&self, id: i32, s: &str) {
        unsafe {
            SetWindowTextW(self.item(id), wide(s).as_ptr());
        }
    }
    fn get(&self, id: i32) -> String {
        unsafe {
            let h = self.item(id);
            let mut buf = vec![0; GetWindowTextLengthW(h) as usize + 1];
            let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
            String::from_utf16_lossy(&buf[..n as usize])
        }
    }
    fn enable(&self, id: i32, on: bool) {
        unsafe {
            EnableWindow(self.item(id), on.into());
        }
    }
    fn checked(&self, id: i32) -> bool {
        self.send(id, BM_GETCHECK, 0, 0) == 1
    }
    fn alert(&self, s: &str) {
        unsafe {
            MessageBoxW(
                self.h,
                wide(s).as_ptr(),
                w!("Dictation Discord Mute"),
                MB_ICONWARNING | MB_OK,
            );
        }
    }
    fn build(&self) -> bool {
        unsafe {
            for Control(id, class, text, style, _) in controls(system_lang(), self.advanced.get()) {
                if CreateWindowExW(
                    0,
                    wide(class).as_ptr(),
                    wide(text).as_ptr(),
                    style | WS_CHILD | WS_VISIBLE,
                    0,
                    0,
                    0,
                    0,
                    self.h,
                    id as HMENU,
                    GetModuleHandleW(null()),
                    null(),
                )
                .is_null()
                {
                    return false;
                }
            }
            self.layout(GetDpiForWindow(self.h), None);
        }
        let cfg = self.config.borrow().clone();
        self.send(
            if cfg.detector == DetectorKind::Wasapi {
                WASAPI
            } else {
                SONIOX
            },
            BM_SETCHECK,
            1,
            0,
        );
        self.send(
            if cfg.mode == ControlMode::Rpc {
                RPC
            } else {
                KEY_MODE
            },
            BM_SETCHECK,
            1,
            0,
        );
        for name in &cfg.wasapi.watch_processes {
            self.send(WATCH, LB_ADDSTRING, 0, wide(name).as_ptr() as isize);
        }
        if cfg.soniox.log_path != Config::default_for(&PATHS.get().unwrap().1).soniox.log_path {
            self.set(LOG, &cfg.soniox.log_path.to_string_lossy());
        }
        self.set(POLL, &cfg.soniox.poll_interval_ms.to_string());
        self.set(CLIENT, &cfg.discord_rpc.client_id);
        self.set(DELAY, &cfg.unmute_delay_ms.to_string());
        for n in 1..=24 {
            self.send(
                KEY,
                CB_ADDSTRING,
                0,
                wide(&format!("F{n}")).as_ptr() as isize,
            );
        }
        self.send(
            KEY,
            CB_SETCURSEL,
            (cfg.keybind.vk().unwrap() - 0x70) as usize,
            0,
        );
        let startup = &self.startup_status;
        self.startup
            .set(*startup == AutostartStatus::EnabledCurrent);
        self.send(STARTUP, BM_SETCHECK, self.startup.get() as usize, 0);
        let mut notes = vec![];
        if matches!(startup, AutostartStatus::EnabledOther(_)) {
            notes.push(tr(
                "チェックすると登録先を現在の場所に変更します。",
                "Check to replace the other startup path with this copy.",
            ));
        }
        if autostart::running_from_temp() {
            notes.push(tr(
                "一時フォルダーから移動してから登録してください。",
                "Move out of Temp before enabling startup.",
            ));
        }
        self.set(STARTUP_NOTE, &notes.join("\r\n"));
        self.modes();
        self.status();
        unsafe { SetTimer(self.h, STATUS_TIMER, 250, None) != 0 }
    }
    fn height(&self) -> i32 {
        client_height(self.advanced.get())
    }
    fn set_advanced(&self, advanced: bool) {
        unsafe {
            if !advanced {
                let focus = GetFocus();
                if DETAILS
                    .iter()
                    .any(|&id| self.item(id) == focus || IsChild(self.item(id), focus) != 0)
                {
                    SetFocus(self.item(ADVANCED));
                }
            }
            self.advanced.set(advanced);
            self.set(
                ADVANCED,
                system_lang().text(if advanced {
                    Text::HideAdvanced
                } else {
                    Text::ShowAdvanced
                }),
            );
            self.modes();
            self.layout(GetDpiForWindow(self.h), None);
        }
    }
    fn layout(&self, dpi: u32, pos: Option<RECT>) {
        let height = self.height();
        unsafe {
            let mut bounds = RECT::default();
            AdjustWindowRectExForDpi(&mut bounds, STYLE, 0, WS_EX_CONTROLPARENT, dpi);
            let mut at = pos.unwrap_or_default();
            if pos.is_none() {
                GetWindowRect(self.h, &mut at);
            }
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let frame_w = bounds.right - bounds.left;
            let frame_h = bounds.bottom - bounds.top;
            let work = (GetMonitorInfoW(MonitorFromRect(&at, MONITOR_DEFAULTTONEAREST), &mut info)
                != 0)
                .then_some(info.rcWork);
            let scale = work.map_or(dpi as i32, |r| {
                (dpi as i32)
                    .min((r.right - r.left - frame_w) * 96 / WIDTH)
                    .min((r.bottom - r.top - frame_h) * 96 / height)
                    .max(48)
            });
            let px = |v: i32| (v * scale + 48) / 96;
            let width = px(WIDTH) + frame_w;
            let height = px(height) + frame_h;
            if let Some(r) = work {
                at.left = at.left.min(r.right - width).max(r.left);
                at.top = at.top.min(r.bottom - height).max(r.top);
            }
            SetWindowPos(
                self.h,
                null_mut(),
                at.left,
                at.top,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let mut metrics = NONCLIENTMETRICSW {
                cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
                ..Default::default()
            };
            if SystemParametersInfoForDpi(
                SPI_GETNONCLIENTMETRICS,
                metrics.cbSize,
                (&raw mut metrics).cast(),
                0,
                dpi,
            ) != 0
            {
                metrics.lfMessageFont.lfHeight =
                    (metrics.lfMessageFont.lfHeight * scale / dpi.max(1) as i32).max(-px(12));
                let font = CreateFontIndirectW(&metrics.lfMessageFont);
                if !font.is_null() {
                    let old = self.font.replace(font);
                    for Control(id, ..) in controls(system_lang(), self.advanced.get()) {
                        self.send(id, WM_SETFONT, font as usize, 1);
                    }
                    if !old.is_null() {
                        DeleteObject(old);
                    }
                }
            }
            for Control(id, _, _, _, [x, y, w, h]) in controls(system_lang(), self.advanced.get()) {
                MoveWindow(self.item(id), px(x), px(y), px(w), px(h), 1);
            }
        }
    }
    fn modes(&self) {
        let wasapi = self.checked(WASAPI);
        if !wasapi {
            self.stop();
        }
        for id in WATCH..=SELECT {
            self.enable(id, wasapi);
        }
        let starting = self.live.borrow().starting;
        self.enable(DETECT, wasapi && !starting);
        let advanced = self.advanced.get();
        let key = self.checked(KEY_MODE);
        for id in DETAILS {
            let visible = advanced && (id != WARNING || key);
            let enabled = match id {
                LOG | LOG_LABEL | POLL | POLL_LABEL => !wasapi,
                KEY => key,
                _ => true,
            };
            unsafe {
                ShowWindow(self.item(id), if visible { SW_SHOW } else { SW_HIDE });
            }
            self.enable(id, visible && enabled);
        }
    }
    fn status(&self) {
        let s = tray::snapshot();
        let lang = system_lang();
        let mut lines = vec![if s.authorizing {
            lang.text(Text::Authorizing)
        } else if s.status == Status::Setup {
            lang.text(Text::SetupBanner)
        } else if s.status == Status::Ready
            && !s.warning
            && !s.login_pending
            && s.recovery.is_none()
            && matches!(s.apply, ApplyState::Idle | ApplyState::Applied { .. })
        {
            lang.text(Text::ReadyBanner)
        } else {
            lang.status(s.status)
        }];
        if s.login_pending {
            lines.push(tr("再認証待ち", "Reauthorization pending"))
        }
        if s.warning {
            lines.push(lang.text(Text::Warning))
        }
        let mut text = lines.join("  |  ");
        if let Some(reason) = s.recovery {
            text.push_str(tr("\r\n検出を停止中。", "\r\nDetection disabled. "));
            text.push_str(lang.text(reason));
        }
        let detail = match s.apply {
            ApplyState::Idle => "",
            ApplyState::Pending { reason, .. } => match reason {
                Reason::Recording => tr(
                    "保存済み・録音とミュート解除の完了後に反映します。",
                    "Saved. Waiting for recording and mute restoration.",
                ),
                Reason::Authorizing => tr(
                    "保存済み・認可後に反映します。",
                    "Saved. Waiting for authorization.",
                ),
                Reason::Applying => tr("設定を反映中", "Applying settings"),
            },
            ApplyState::Failed { message, .. } => message,
            ApplyState::Applied { .. } => tr("設定反映済み", "Settings applied"),
        };
        if !detail.is_empty() && !text.contains(detail) {
            text.push_str("\r\n");
            text.push_str(detail);
        }
        if *self.banner.borrow() != text {
            self.set(BAR, &text);
            self.banner.replace(text);
        }
        self.enable(SAVE, !s.apply.pending());
        self.enable(
            LOGIN,
            !s.apply.pending()
                && !s.login_pending
                && s.recovery.is_none()
                && s.status != Status::Setup,
        );
    }
    fn command(&self, id: i32) {
        match id {
            WASAPI | SONIOX | RPC | KEY_MODE => self.modes(),
            REMOVE => {
                let row = self.send(WATCH, LB_GETCURSEL, 0, 0);
                if row >= 0 {
                    self.config
                        .borrow_mut()
                        .wasapi
                        .watch_processes
                        .remove(row as usize);
                    self.send(WATCH, LB_DELETESTRING, row as usize, 0);
                }
            }
            ADD => self.add(&self.get(EXE)),
            i if (PRESET..PRESET + 4).contains(&i) => self.add(PRESETS[(i - PRESET) as usize]),
            DETECT => self.toggle(),
            SELECT => {
                let row = self.send(CANDIDATES, LB_GETCURSEL, 0, 0) as usize;
                let candidate = self.live.borrow().rows.get(row).cloned();
                if let Some(c) = candidate {
                    self.add(&c.executable)
                }
            }
            ADVANCED => self.set_advanced(!self.advanced.get()),
            PORTAL | GUIDE => unsafe {
                let url = if id == PORTAL {
                    w!("https://discord.com/developers/applications")
                } else if system_lang() == Lang::Ja {
                    w!(
                        "https://github.com/paisu-supai/dictation-discord-mute#2-discord-に自分用のアプリを登録する"
                    )
                } else {
                    w!(
                        "https://github.com/paisu-supai/dictation-discord-mute/blob/main/README.en.md#2-register-a-personal-discord-application"
                    )
                };
                if ShellExecuteW(self.h, w!("open"), url, null(), null(), SW_SHOWNORMAL) as isize
                    <= 32
                {
                    self.alert(tr(
                        "ブラウザーを開けません。",
                        "Could not open the browser.",
                    ));
                }
            },
            COPY => {
                if !copy_redirect(self.h) {
                    self.alert(tr("コピーできません。", "Could not copy the redirect URI."))
                }
            }
            LOGIN if !tray::snapshot().apply.pending() => tray::send(Menu::Login),
            SAVE | 1 if !tray::snapshot().apply.pending() => self.save(),
            CLOSE | 2 => close(),
            _ => {}
        }
    }
    fn add(&self, name: &str) {
        let result = add_process(&mut self.config.borrow_mut().wasapi.watch_processes, name);
        match result {
            Ok(exe) => {
                let row = self.send(WATCH, LB_ADDSTRING, 0, wide(&exe).as_ptr() as isize);
                self.send(WATCH, LB_SETCURSEL, row as usize, 0);
                self.set(EXE, "");
            }
            Err(error) => self.alert(system_lang().text(match error {
                ProcessInputError::Duplicate => Text::Duplicate,
                ProcessInputError::Invalid => Text::InvalidProcess,
                ProcessInputError::Limit => Text::Limit,
            })),
        }
    }
    fn read_config(&self) -> Result<Config, (i32, Text)> {
        let local = &PATHS.get().unwrap().1;
        let mut cfg = self.config.borrow().clone();
        cfg.detector = if self.checked(WASAPI) {
            DetectorKind::Wasapi
        } else {
            DetectorKind::SonioxLog
        };
        cfg.mode = if self.checked(RPC) {
            ControlMode::Rpc
        } else {
            ControlMode::RpcReadKeybind
        };
        cfg.discord_rpc.client_id = self.get(CLIENT).trim().into();
        cfg.unmute_delay_ms = self.get(DELAY).parse().unwrap_or(u64::MAX);
        cfg.keybind.toggle_mute = format!("F{}", self.send(KEY, CB_GETCURSEL, 0, 0) + 1);
        if cfg.detector == DetectorKind::SonioxLog {
            cfg.soniox.log_path = self.get(LOG).into();
            cfg.soniox.poll_interval_ms = self.get(POLL).parse().unwrap_or(0);
        }
        if cfg.validate_connectable(local).is_err() {
            let id = &cfg.discord_rpc.client_id;
            let error = if id.starts_with('0')
                || !id.bytes().all(|b| b.is_ascii_digit())
                || id.parse::<u64>().is_err()
            {
                (CLIENT, Text::InvalidClientId)
            } else if cfg.detector == DetectorKind::Wasapi && cfg.wasapi.watch_processes.is_empty()
            {
                (EXE, Text::MissingApp)
            } else if !cfg.soniox.log_path.is_absolute() {
                (LOG, Text::InvalidLog)
            } else if !(10..=500).contains(&cfg.soniox.poll_interval_ms) {
                (POLL, Text::InvalidPoll)
            } else if cfg.unmute_delay_ms > 5000 {
                (DELAY, Text::InvalidDelay)
            } else {
                (EXE, Text::InvalidProcess)
            };
            if DETAILS.contains(&error.0) && !self.advanced.get() {
                self.set_advanced(true);
            }
            return Err(error);
        }
        Ok(cfg)
    }
    fn save(&self) {
        if tray::snapshot().apply.pending() {
            return;
        }
        let (path, local) = PATHS.get().unwrap();
        let cfg = match self.read_config() {
            Ok(cfg) => cfg,
            Err((field, message)) => {
                self.alert(system_lang().text(message));
                unsafe {
                    SetFocus(self.item(field));
                }
                return;
            }
        };
        if cfg.save(path, local).is_err() {
            self.alert(system_lang().text(Text::SaveFailed));
            return;
        }
        self.config.replace(cfg);
        tray::reload();
        self.status();
        let enabled = self.checked(STARTUP);
        if enabled != self.startup.get() {
            if autostart::set_enabled(enabled).is_ok() {
                self.startup.set(enabled);
                self.set(
                    STARTUP_NOTE,
                    if autostart::running_from_temp() {
                        system_lang().text(Text::TempWarning)
                    } else {
                        ""
                    },
                );
            } else {
                self.alert(system_lang().status(Status::RegistryError));
            }
        }
    }

    fn shutdown(&self) {
        if !self.destroying.replace(true) {
            unsafe {
                KillTimer(self.h, STATUS_TIMER);
            }
            self.stop();
        }
    }
    fn stop(&self) {
        let timer = self.live.borrow_mut().invalidate();
        if let Some(timer) = timer {
            unsafe {
                KillTimer(self.h, timer);
            }
            if let Some(mut probe) = self.probe.take() {
                probe.request_stop();
                RETIRED.with_borrow_mut(|workers| workers.push(probe));
            }
            if !self.destroying.get() {
                self.set(DETECT, system_lang().text(Text::Detect));
                self.enable(DETECT, self.checked(WASAPI));
                self.refresh_rows();
            }
        }
    }
    fn toggle(&self) {
        if self.live.borrow().timer.is_some() {
            self.stop();
            return;
        }
        self.enable(DETECT, false);
        if self.destroying.get() {
            return;
        }
        let Ok(probe) = LiveProbe::start() else {
            self.enable(DETECT, true);
            self.alert(system_lang().text(Text::ProbeFailed));
            return;
        };
        let timer = NEXT_TIMER.get();
        NEXT_TIMER.set(timer.wrapping_add(1).max(2));
        self.probe.replace(Some(probe));
        self.live.borrow_mut().begin(timer);
        self.send(CANDIDATES, LB_RESETCONTENT, 0, 0);
        if unsafe { SetTimer(self.h, timer, 100, None) } == 0 {
            self.stop();
            self.alert(system_lang().text(Text::ProbeFailed));
        }
    }
    fn tick(&self, timer: usize) {
        let update = {
            let probe = self.probe.borrow();
            let Some(probe) = probe.as_ref() else { return };
            self.live
                .borrow_mut()
                .drain(timer, || probe.messages().try_recv())
        };
        match update {
            Tick::Skip => return,
            Tick::Failed => {
                self.stop();
                self.alert(system_lang().text(Text::ProbeFailed));
                return;
            }
            Tick::Ready => {
                self.set(DETECT, system_lang().text(Text::Stop));
                self.enable(DETECT, true);
            }
            Tick::Changed => {}
        }
        self.refresh_rows();
    }
    fn refresh_rows(&self) {
        let index = self.send(CANDIDATES, LB_GETCURSEL, 0, 0) as usize;
        let (rows, selected) = {
            let mut live = self.live.borrow_mut();
            let rows = live.model.candidates();
            if live.rows == rows {
                return;
            }
            let selected = live
                .rows
                .get(index)
                .and_then(|old| rows.iter().position(|r| r.executable == old.executable));
            live.rows = rows.clone();
            (rows, selected)
        };
        self.send(CANDIDATES, LB_RESETCONTENT, 0, 0);
        for c in rows {
            let label = match c.status {
                CandidateStatus::Confirmed => tr("確認済み（開始・停止）", "Confirmed"),
                CandidateStatus::ActiveNow => tr("現在使用中", "Active"),
                CandidateStatus::StoppedUnconfirmed => tr("停止未確認", "Unconfirmed"),
            };
            let line = format!("[{label}]  {}", c.display_name);
            self.send(CANDIDATES, LB_ADDSTRING, 0, wide(&line).as_ptr() as isize);
        }
        if let Some(i) = selected {
            self.send(CANDIDATES, LB_SETCURSEL, i, 0);
        }
    }
}

#[derive(Default)]
struct Live {
    timer: Option<usize>,
    starting: bool,
    model: LiveDetectorState,
    rows: Vec<DetectedCandidate>,
}
#[derive(PartialEq, Debug)]
enum Tick {
    Skip,
    Changed,
    Ready,
    Failed,
}
impl Live {
    fn begin(&mut self, timer: usize) {
        *self = Self {
            timer: Some(timer),
            starting: true,
            ..Self::default()
        };
    }
    fn invalidate(&mut self) -> Option<usize> {
        self.starting = false;
        self.model.apply(&ProbeMessage::Stopped);
        self.timer.take()
    }
    fn drain(
        &mut self,
        timer: usize,
        mut recv: impl FnMut() -> Result<ProbeMessage, TryRecvError>,
    ) -> Tick {
        if self.timer != Some(timer) {
            return Tick::Skip;
        }
        let mut update = Tick::Skip;
        for _ in 0..64 {
            match recv() {
                Ok(ProbeMessage::Ready) => {
                    self.starting = false;
                    update = Tick::Ready;
                }
                Ok(ProbeMessage::Error(_) | ProbeMessage::Stopped)
                | Err(TryRecvError::Disconnected) => return Tick::Failed,
                Err(TryRecvError::Empty) => break,
                Ok(m) => {
                    self.model.apply(&m);
                    if update == Tick::Skip {
                        update = Tick::Changed
                    }
                }
            }
        }
        update
    }
}

fn copy_redirect(h: HWND) -> bool {
    struct Clipboard;
    impl Drop for Clipboard {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }
    let data = wide("https://127.0.0.1");
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2);
        if mem.is_null() {
            return false;
        }
        let ptr = GlobalLock(mem).cast::<u16>();
        if ptr.is_null() {
            GlobalFree(mem);
            return false;
        }
        ptr.copy_from_nonoverlapping(data.as_ptr(), data.len());
        GlobalUnlock(mem);
        for attempt in 0..5 {
            if OpenClipboard(h) == 0 {
                if attempt < 4 {
                    thread::sleep(Duration::from_millis(8));
                }
                continue;
            }
            let _guard = Clipboard;
            if EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT as u32, mem).is_null() {
                return true;
            }
            break;
        }
        GlobalFree(mem);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

    fn defaults() -> Config {
        static INIT: std::sync::Once = std::sync::Once::new();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target");
        INIT.call_once(|| init(root.join("test-settings.toml"), root.clone()));
        Config::default_for(&root)
    }

    fn window(cfg: Config) -> Rc<Ui> {
        lookup(create(cfg, AutostartStatus::Disabled)).unwrap()
    }

    fn visible(ui: &Ui, id: i32) -> bool {
        unsafe { GetWindowLongW(ui.item(id), GWL_STYLE) as u32 & WS_VISIBLE != 0 }
    }

    fn tab_order(ui: &Ui) -> Vec<i32> {
        let mut item = ui.item(ADVANCED);
        let mut order = Vec::new();
        unsafe {
            loop {
                item = GetNextDlgTabItem(ui.h, item, 0);
                assert!(!item.is_null());
                let id = GetDlgCtrlID(item);
                assert!(!order.contains(&id));
                order.push(id);
                if id == ADVANCED {
                    return order;
                }
            }
        }
    }

    #[test]
    fn initial_expansion_follows_nondefault_modes_and_delay() {
        for i in 0..4 {
            let mut cfg = defaults();
            match i {
                1 => cfg.detector = DetectorKind::SonioxLog,
                2 => cfg.mode = ControlMode::RpcReadKeybind,
                3 => cfg.unmute_delay_ms = 0,
                _ => {}
            }
            let ui = window(cfg);
            assert_eq!(ui.advanced.get(), i != 0);
            assert_eq!(visible(&ui, DELAY), i != 0);
            assert_eq!(visible(&ui, WARNING), i == 2);
            close();
        }
    }

    #[test]
    fn collapsing_moves_focus_to_toggle() {
        let ui = window(defaults());
        ui.set_advanced(true);
        unsafe {
            SetFocus(ui.item(DELAY));
            assert_eq!(GetFocus(), ui.item(DELAY));
            ui.set_advanced(false);
            assert_eq!(GetFocus(), ui.item(ADVANCED));
        }
        close();
    }

    #[test]
    fn collapsed_controls_leave_tab_order_and_keep_values() {
        let ui = window(defaults());
        ui.set(CLIENT, "123");
        ui.send(ADVANCED, BM_CLICK, 0, 0);
        assert!(!visible(&ui, WARNING));
        ui.send(SONIOX, BM_CLICK, 0, 0);
        ui.send(KEY_MODE, BM_CLICK, 0, 0);
        ui.set(LOG, r"C:\dictation.log");
        ui.set(POLL, "42");
        ui.set(DELAY, "750");
        ui.send(KEY, CB_SETCURSEL, 12, 0);
        let tabs = tab_order(&ui);
        for id in [LOG, POLL, KEY, DELAY] {
            assert!(tabs.contains(&id), "{tabs:?}");
        }
        assert!(visible(&ui, WARNING));
        ui.send(ADVANCED, BM_CLICK, 0, 0);
        let tabs = tab_order(&ui);
        assert!(tabs.contains(&CLIENT) && tabs.contains(&CLOSE));
        for id in DETAILS {
            assert!(!visible(&ui, id), "{id}");
            assert_eq!(unsafe { IsWindowEnabled(ui.item(id)) }, 0, "{id}");
            assert!(!tabs.contains(&id));
        }
        for id in WATCH..=SELECT {
            assert_eq!(unsafe { IsWindowEnabled(ui.item(id)) }, 0, "{id}");
        }
        let cfg = ui.read_config().unwrap();
        assert_eq!(cfg.detector, DetectorKind::SonioxLog);
        assert_eq!(cfg.mode, ControlMode::RpcReadKeybind);
        assert_eq!(cfg.keybind.toggle_mute, "F13");
        assert_eq!(cfg.unmute_delay_ms, 750);
        assert_eq!(cfg.soniox.log_path, PathBuf::from(r"C:\dictation.log"));
        assert_eq!(cfg.soniox.poll_interval_ms, 42);
        close();
    }

    #[test]
    fn validation_reveals_only_the_section_with_the_error() {
        let ui = window(defaults());
        for id in ["", "012", "abc", "18446744073709551616"] {
            ui.set(CLIENT, id);
            assert_eq!(
                ui.read_config().err(),
                Some((CLIENT, Text::InvalidClientId))
            );
        }
        ui.set(CLIENT, "123");
        ui.send(WATCH, LB_SETCURSEL, 0, 0);
        ui.command(REMOVE);
        assert_eq!(ui.read_config().err(), Some((EXE, Text::MissingApp)));
        assert!(!ui.advanced.get());
        ui.command(PRESET);
        ui.set(DELAY, "oops");
        assert_eq!(ui.read_config().err(), Some((DELAY, Text::InvalidDelay)));
        assert!(visible(&ui, DELAY));
        ui.set(DELAY, "100");
        ui.send(SONIOX, BM_CLICK, 0, 0);
        for (field, value, error) in [
            (LOG, "relative", Text::InvalidLog),
            (POLL, "501", Text::InvalidPoll),
        ] {
            ui.set(field, value);
            ui.set_advanced(false);
            assert_eq!(ui.read_config().err(), Some((field, error)));
            assert!(visible(&ui, field));
            assert_ne!(unsafe { IsWindowEnabled(ui.item(field)) }, 0);
            ui.set(field, "");
        }
        close();
    }

    #[test]
    fn labels_fit_in_both_languages() {
        let ui = window(defaults());
        for advanced in [false, true] {
            ui.set_advanced(advanced);
            if advanced {
                ui.send(KEY_MODE, BM_CLICK, 0, 0);
            }
            for dpi in [96, 144, 192] {
                ui.layout(dpi, None);
                unsafe {
                    let dc = GetDC(ui.h);
                    let old = SelectObject(dc, ui.font.get());
                    for lang in [Lang::Ja, Lang::En] {
                        for Control(id, class, text, style, _) in controls(lang, advanced) {
                            if !visible(&ui, id) || !matches!(class, "STATIC" | "BUTTON") {
                                continue;
                            }
                            let mut rect = RECT::default();
                            GetClientRect(ui.item(id), &mut rect);
                            let mut bounds = rect;
                            let flags = if class == "BUTTON" || id == LABEL + 1 {
                                DT_SINGLELINE
                            } else {
                                DT_WORDBREAK
                            };
                            let text = if id == BAR {
                                lang.text(Text::SetupBanner)
                            } else {
                                text
                            };
                            if text.is_empty() {
                                continue;
                            }
                            assert!(
                                DrawTextW(
                                    dc,
                                    wide(text).as_ptr(),
                                    -1,
                                    &mut bounds,
                                    flags | DT_CALCRECT,
                                ) > 0
                            );
                            let padding = if class == "BUTTON" {
                                if style & 0xf == BS_AUTORADIOBUTTON as u32 || id == STARTUP {
                                    20
                                } else {
                                    8
                                }
                            } else {
                                0
                            };
                            assert!(
                                bounds.right + padding <= rect.right
                                    && bounds.bottom <= rect.bottom,
                                "{dpi} DPI {text}: {}x{} in {}x{}",
                                bounds.right,
                                bounds.bottom,
                                rect.right,
                                rect.bottom
                            );
                        }
                    }
                    SelectObject(dc, old);
                    ReleaseDC(ui.h, dc);
                }
            }
        }
        close();
    }
    fn assert_layout(ui: &Ui, dpi: u32) {
        ui.layout(dpi, None);
        assert!(!ui.font.get().is_null());
        unsafe {
            let mut client = RECT::default();
            let mut origin = POINT::default();
            assert_ne!(GetClientRect(ui.h, &mut client), 0);
            assert_ne!(ClientToScreen(ui.h, &mut origin), 0);
            let mut rects: Vec<(i32, RECT)> = vec![];
            let mut outside = vec![];
            let mut overlaps = vec![];
            for Control(id, ..) in controls(system_lang(), ui.advanced.get()) {
                if !visible(ui, id) {
                    continue;
                }
                let mut r = RECT::default();
                assert_ne!(GetWindowRect(ui.item(id), &mut r), 0);
                OffsetRect(&mut r, -origin.x, -origin.y);
                assert!(r.right > r.left && r.bottom > r.top);
                if r.left < 0 || r.top < 0 || r.right > client.right || r.bottom > client.bottom {
                    outside.push(id);
                }
                for (other, rect) in &rects {
                    if IntersectRect(&mut RECT::default(), &r, rect) != 0 {
                        overlaps.push((*other, id));
                    }
                }
                rects.push((id, r));
            }
            assert_eq!(outside.len(), 0, "{dpi} DPI: {outside:?}");
            assert_eq!(overlaps.len(), 0, "{dpi} DPI: {overlaps:?}");
            let mut list = RECT::default();
            GetClientRect(ui.item(CANDIDATES), &mut list);
            let row = ui.send(CANDIDATES, LB_GETITEMHEIGHT, 0, 0) as i32;
            assert!(
                row > 0 && list.bottom >= 4 * row,
                "{dpi} DPI: {} vs 4 x {row}",
                list.bottom
            );
        }
    }

    #[test]
    fn hidden_windows_release_state_and_rebuild_at_new_dpi() {
        for _ in 0..100 {
            let ui = window(defaults());
            let weak = Rc::downgrade(&ui);
            assert!(ui.checked(WASAPI) && ui.checked(RPC));
            assert_eq!(ui.send(KEY, CB_GETCOUNT, 0, 0), 24);
            for dpi in [96, 144, 192] {
                assert_layout(&ui, dpi);
            }
            ui.set_advanced(true);
            ui.send(SONIOX, BM_CLICK, 0, 0);
            assert!(ui.checked(SONIOX) && !ui.checked(WASAPI));
            ui.send(KEY_MODE, BM_CLICK, 0, 0);
            assert!(ui.checked(KEY_MODE) && !ui.checked(RPC) && ui.checked(SONIOX));
            unsafe {
                assert_eq!(IsWindowEnabled(ui.item(DETECT)), 0);
                assert_ne!(IsWindowEnabled(ui.item(LOG)), 0);
                assert_ne!(IsWindowEnabled(ui.item(KEY)), 0);
            }
            for dpi in [96, 144, 192] {
                assert_layout(&ui, dpi);
            }
            drop(ui);
            close();
            assert!(hwnd().is_null() && weak.upgrade().is_none());
        }
    }
    #[test]
    fn repeated_close_invalidates_queued_timers() {
        let mut live = Live::default();
        for timer in 2..102 {
            live.begin(timer);
            assert_eq!(live.drain(timer - 1, || panic!()), Tick::Skip);
            assert_eq!(live.invalidate(), Some(timer));
            assert_eq!(live.invalidate(), None);
            assert_eq!(live.drain(timer, || panic!()), Tick::Skip);
        }
    }
    #[test]
    fn bounded_drain_waits_for_ready_and_detects_disconnect() {
        let mut live = Live::default();
        live.begin(2);
        let mut count = 0;
        assert_eq!(
            live.drain(2, || {
                count += 1;
                Ok(ProbeMessage::Resynced)
            }),
            Tick::Changed
        );
        assert_eq!(count, 64);
        assert!(live.starting);
        let mut ready = Some(ProbeMessage::Ready);
        assert_eq!(
            live.drain(2, || ready.take().ok_or(TryRecvError::Empty)),
            Tick::Ready
        );
        assert!(!live.starting);
        assert_eq!(
            live.drain(2, || Err(TryRecvError::Disconnected)),
            Tick::Failed
        );
    }
}
