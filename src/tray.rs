use crate::autostart;
use dictation_discord_mute::{logging::Status, wide};
use std::{
    ptr::{null, null_mut},
    sync::{
        Mutex, OnceLock,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::Duration,
};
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
    Reload,
    Log,
    Login,
    Exit,
    Wake,
}
static TX: OnceLock<Sender<Menu>> = OnceLock::new();
static STATE: Mutex<(Status, bool, bool)> = Mutex::new((Status::Starting, false, false));
static TASKBAR: OnceLock<u32> = OnceLock::new();
const CALLBACK: u32 = WM_APP + 1;
pub fn status(s: Status, paused: bool, warning: bool) {
    *STATE.lock().unwrap() = (s, paused, warning)
}
fn send(m: Menu) {
    let _ = TX.get().unwrap().send(m);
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
        let tip = wide(&format!("Dictation Discord Mute - {}", s.label()));
        data.szTip[..tip.len()].copy_from_slice(&tip);
        let ok = Shell_NotifyIconW(op, &data);
        DestroyIcon(icon);
        ok != 0
    }
}
fn popup(hwnd: HWND) {
    let (s, paused, warning) = *STATE.lock().unwrap();
    unsafe {
        let menu = CreatePopupMenu();
        for (id, text) in [
            s.label(),
            if paused {
                "再開"
            } else {
                "一時停止（自動ミュートを解除）"
            },
            "設定ファイルを開く",
            "設定を再読み込み",
            "ログファイルを開く",
            "Discord 再認証",
            "Windows 起動時に自動起動",
            "終了",
        ]
        .iter()
        .enumerate()
        {
            let flags = if id == 0 {
                MF_GRAYED
            } else if id == 6 && autostart::enabled() {
                MF_CHECKED
            } else {
                MF_STRING
            };
            AppendMenuW(menu, flags, id, wide(text).as_ptr());
        }
        if warning {
            AppendMenuW(
                menu,
                MF_GRAYED,
                8,
                wide("警告履歴・ミュート復元未確認").as_ptr(),
            );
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
            2 => send(Menu::Config),
            3 => send(Menu::Reload),
            4 => send(Menu::Log),
            5 => send(Menu::Login),
            6 => {
                if !autostart::toggle() {
                    message(Status::RegistryError.label())
                }
            }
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
        CALLBACK if lp as u32 == WM_RBUTTONUP => popup(hwnd),
        WM_POWERBROADCAST if wp as u32 == PBT_APMRESUMEAUTOMATIC => send(Menu::Wake),
        WM_QUERYENDSESSION => return 1,
        WM_ENDSESSION if wp == 0 => return 0,
        WM_ENDSESSION => {
            send(Menu::Exit);
            for _ in 0..90 {
                if FINISHED.load(std::sync::atomic::Ordering::Acquire) {
                    break;
                }
                thread::sleep(Duration::from_millis(50))
            }
        }
        WM_CLOSE => send(Menu::Exit),
        m if Some(&m) == TASKBAR.get() => unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        },
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    0
}
static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static INVALID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn invalid_config() {
    INVALID.store(true, std::sync::atomic::Ordering::Release);
}
pub fn finish() {
    FINISHED.store(true, std::sync::atomic::Ordering::Release)
}
pub fn start() -> (Receiver<Menu>, thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    TX.set(tx).unwrap();
    let handle = thread::spawn(|| unsafe {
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
            message("トレイの初期化に失敗しました");
            send(Menu::Exit);
            return;
        }
        let mut last = None;
        let mut msg = MSG::default();
        while !FINISHED.load(std::sync::atomic::Ordering::Acquire) {
            if INVALID.swap(false, std::sync::atomic::Ordering::AcqRel) {
                let mut data = NOTIFYICONDATAW {
                    cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd,
                    uID: 1,
                    uFlags: NIF_INFO,
                    dwInfoFlags: NIIF_WARNING,
                    ..Default::default()
                };
                let text = wide("設定に誤りがあります。現在の設定を使い続けます。");
                data.szInfo[..text.len()].copy_from_slice(&text);
                Shell_NotifyIconW(NIM_MODIFY, &data);
            }
            let s = STATE.lock().unwrap().0;
            let add = GetWindowLongPtrW(hwnd, GWLP_USERDATA) == 0;
            if add || last != Some(s) {
                let ok = notify(hwnd, if add { NIM_ADD } else { NIM_MODIFY }, s);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, ok as isize);
                last = Some(s)
            }
            MsgWaitForMultipleObjects(0, null(), 0, 250, QS_ALLINPUT);
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
        }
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
    }
}
