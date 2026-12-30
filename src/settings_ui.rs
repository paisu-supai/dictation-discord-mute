use crate::{
    autostart::{self, AutostartStatus},
    detector::LiveProbe,
    tray::{self, ApplyState, Menu, Reason, tr},
};
use dictation_discord_mute::{
    config::{Config, ControlMode, DetectorKind},
    i18n::{Text, system_lang},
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
            Input::KeyboardAndMouse::{EnableWindow, SetFocus},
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
const HEIGHT: i32 = 566;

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
            h = create(config, autostart::status());
            if h.is_null() {
                tray::message(tr("設定画面を開けません。", "Could not open settings."));
                return;
            }
            ShowWindow(h, SW_SHOW);
            SetFocus(GetDlgItem(h, CLIENT));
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
            HEIGHT,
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
const LABEL: i32 = 100;

struct Control(i32, &'static str, &'static str, u32, [i32; 4]);
fn controls() -> Vec<Control> {
    let lang = system_lang();
    let t = |key| lang.text(key);
    let button = WS_TABSTOP;
    let radio = BS_AUTORADIOBUTTON as u32;
    let edit = WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32;
    let list = WS_TABSTOP | WS_BORDER | WS_VSCROLL | LBS_NOINTEGRALHEIGHT as u32;
    vec![
        Control(BAR, "STATIC", "", 0, [16, 10, 834, 48]),
        Control(
            WASAPI,
            "BUTTON",
            tr("WASAPI（汎用・推奨）", "WASAPI (recommended)"),
            button | radio | WS_GROUP,
            [16, 62, 220, 24],
        ),
        Control(
            SONIOX,
            "BUTTON",
            tr("Soniox ログ監視", "Soniox log"),
            radio,
            [240, 62, 178, 24],
        ),
        Control(
            LABEL,
            "STATIC",
            t(Text::WatchProcesses),
            WS_GROUP,
            [16, 92, 396, 20],
        ),
        Control(WATCH, "LISTBOX", "", list, [16, 114, 310, 64]),
        Control(
            REMOVE,
            "BUTTON",
            t(Text::Remove),
            button,
            [332, 114, 86, 27],
        ),
        Control(EXE, "EDIT", "", edit, [16, 184, 310, 25]),
        Control(ADD, "BUTTON", t(Text::Add), button, [332, 183, 86, 27]),
        Control(PRESET, "BUTTON", PRESETS[0], button, [16, 216, 198, 26]),
        Control(
            PRESET + 1,
            "BUTTON",
            PRESETS[1],
            button,
            [220, 216, 198, 26],
        ),
        Control(PRESET + 2, "BUTTON", PRESETS[2], button, [16, 246, 198, 26]),
        Control(
            PRESET + 3,
            "BUTTON",
            PRESETS[3],
            button,
            [220, 246, 198, 26],
        ),
        Control(
            DETECT,
            "BUTTON",
            tr("マイク検出を開始", "Start mic detection"),
            button,
            [16, 283, 158, 28],
        ),
        Control(
            LABEL + 1,
            "STATIC",
            t(Text::Instructions),
            0,
            [180, 289, 247, 22],
        ),
        Control(CANDIDATES, "LISTBOX", "", list, [16, 316, 402, 73]),
        Control(
            SELECT,
            "BUTTON",
            tr("選択を追加", "Add selected"),
            button,
            [260, 394, 158, 27],
        ),
        Control(
            LABEL + 2,
            "STATIC",
            tr(
                "Soniox ログのパス（空欄なら既定）",
                "Soniox log path (blank for default)",
            ),
            0,
            [16, 427, 402, 20],
        ),
        Control(LOG, "EDIT", "", edit, [16, 448, 402, 25]),
        Control(
            LABEL + 3,
            "STATIC",
            tr("監視間隔（10～500 ミリ秒）", "Poll interval (10–500 ms)"),
            0,
            [16, 482, 280, 23],
        ),
        Control(POLL, "EDIT", "", edit, [308, 479, 110, 25]),
        Control(
            LABEL + 4,
            "STATIC",
            tr("Discord との接続", "Discord connection"),
            0,
            [448, 66, 402, 20],
        ),
        Control(
            LABEL + 5,
            "STATIC",
            tr(
                "1. アプリを作り、OAuth2 で Public Client をオンにします。\r\n2. Redirect URI に https://127.0.0.1 を登録します。\r\n3. Application ID を下に貼り付けます。\r\nClient Secret は入力しないでください。",
                "1. Create an app and enable Public Client under OAuth2.\r\n2. Register https://127.0.0.1 as a redirect URI.\r\n3. Paste the Application ID below.\r\nDo not enter your Client Secret.",
            ),
            0,
            [448, 92, 402, 82],
        ),
        Control(
            PORTAL,
            "BUTTON",
            t(Text::Portal),
            button,
            [448, 178, 402, 28],
        ),
        Control(
            COPY,
            "BUTTON",
            tr("https://127.0.0.1 をコピー", "Copy https://127.0.0.1"),
            button,
            [448, 210, 402, 28],
        ),
        Control(
            LABEL + 6,
            "STATIC",
            "Application ID (client_id)",
            0,
            [448, 249, 402, 20],
        ),
        Control(CLIENT, "EDIT", "", edit, [448, 270, 402, 26]),
        Control(
            RPC,
            "BUTTON",
            tr("RPC 直接制御（推奨）", "RPC direct control (recommended)"),
            button | radio | WS_GROUP,
            [448, 304, 402, 23],
        ),
        Control(
            KEY_MODE,
            "BUTTON",
            tr("RPC 読み取り＋キーバインド", "Read RPC and send a key"),
            radio,
            [448, 332, 295, 23],
        ),
        Control(
            KEY,
            "COMBOBOX",
            "",
            button | WS_GROUP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
            [748, 330, 102, 220],
        ),
        Control(
            WARNING,
            "STATIC",
            tr(
                "Discord のミュート切替にも同じキーを設定してください。他のアプリへの誤入力を避けるには F13～F24 を推奨します。",
                "Set the same Toggle Mute key in Discord. Use F13–F24 to reduce accidental input in other apps.",
            ),
            0,
            [448, 360, 402, 53],
        ),
        Control(LABEL + 7, "STATIC", t(Text::Delay), 0, [448, 420, 290, 21]),
        Control(DELAY, "EDIT", "", edit, [748, 417, 102, 25]),
        Control(
            STARTUP,
            "BUTTON",
            t(Text::Autostart),
            button | BS_AUTOCHECKBOX as u32,
            [448, 448, 402, 22],
        ),
        Control(LABEL + 8, "STATIC", "", 0, [448, 472, 402, 48]),
        Control(
            SAVE,
            "BUTTON",
            t(Text::Connect),
            button | BS_DEFPUSHBUTTON as u32,
            [334, 523, 184, 30],
        ),
        Control(LOGIN, "BUTTON", t(Text::Login), button, [526, 523, 184, 30]),
        Control(CLOSE, "BUTTON", t(Text::Close), button, [718, 523, 132, 30]),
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
            for Control(id, class, text, style, _) in controls() {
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
        self.set(LABEL + 8, &notes.join("\r\n"));
        self.modes();
        self.status();
        unsafe { SetTimer(self.h, STATUS_TIMER, 250, None) != 0 }
    }
    fn layout(&self, dpi: u32, pos: Option<RECT>) {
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
                    .min((r.bottom - r.top - frame_h) * 96 / HEIGHT)
                    .max(48)
            });
            let px = |v: i32| (v * scale + 48) / 96;
            let width = px(WIDTH) + frame_w;
            let height = px(HEIGHT) + frame_h;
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
                    metrics.lfMessageFont.lfHeight * scale / dpi.max(1) as i32;
                let font = CreateFontIndirectW(&metrics.lfMessageFont);
                if !font.is_null() {
                    let old = self.font.replace(font);
                    for Control(id, ..) in controls() {
                        self.send(id, WM_SETFONT, font as usize, 1);
                    }
                    if !old.is_null() {
                        DeleteObject(old);
                    }
                }
            }
            for Control(id, _, _, _, [x, y, w, h]) in controls() {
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
        self.enable(LOG, !wasapi);
        self.enable(POLL, !wasapi);
        let key = self.checked(KEY_MODE);
        self.enable(KEY, key);
        unsafe {
            ShowWindow(self.item(WARNING), if key { SW_SHOW } else { SW_HIDE });
        }
    }
    fn status(&self) {
        let s = tray::snapshot();
        let lang = system_lang();
        let mut lines = vec![if s.authorizing {
            lang.text(Text::Authorizing)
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
            PORTAL => unsafe {
                if ShellExecuteW(
                    self.h,
                    w!("open"),
                    w!("https://discord.com/developers/applications"),
                    null(),
                    null(),
                    SW_SHOWNORMAL,
                ) as isize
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
    fn save(&self) {
        if tray::snapshot().apply.pending() {
            return;
        }
        let (path, local) = PATHS.get().unwrap();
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
            self.alert(tr("数字の Application ID、監視するアプリまたはログの絶対パス、監視間隔（10～500）、解除時間（0～5000）を確認してください。","Check the numeric Application ID, monitored apps or absolute log path, poll interval (10–500) and delay (0–5000)."));
            return;
        }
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
                    LABEL + 8,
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
                self.set(DETECT, tr("マイク検出を開始", "Start mic detection"));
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
                self.set(DETECT, tr("マイク検出を停止", "Stop mic detection"));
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
    #[test]
    fn hidden_windows_release_state_and_rebuild_at_new_dpi() {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
        let root = dir.path();
        init(root.join("config.toml"), root.to_owned());
        for _ in 0..100 {
            let h = create(Config::default_for(root), AutostartStatus::Disabled);
            assert!(!h.is_null());
            let ui = lookup(h).unwrap();
            let weak = Rc::downgrade(&ui);
            assert!(ui.checked(WASAPI) && ui.checked(RPC));
            assert_eq!(ui.send(KEY, CB_GETCOUNT, 0, 0), 24);
            ui.send(SONIOX, BM_CLICK, 0, 0);
            assert!(ui.checked(SONIOX) && !ui.checked(WASAPI));
            ui.send(KEY_MODE, BM_CLICK, 0, 0);
            assert!(ui.checked(KEY_MODE) && !ui.checked(RPC) && ui.checked(SONIOX));
            unsafe {
                use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
                assert_eq!(IsWindowEnabled(ui.item(DETECT)), 0);
                assert_ne!(IsWindowEnabled(ui.item(LOG)), 0);
                assert_ne!(IsWindowEnabled(ui.item(KEY)), 0);
            }
            ui.layout(144, None);
            assert!(!ui.font.get().is_null());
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
