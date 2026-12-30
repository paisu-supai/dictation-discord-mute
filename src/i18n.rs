use crate::logging::Status;
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Ja,
    En,
}

pub fn system_lang() -> Lang {
    if unsafe { GetUserDefaultUILanguage() } & 0x03ff == 0x11 {
        Lang::Ja
    } else {
        Lang::En
    }
}

pub fn copy_utf16_bounded(dst: &mut [u16], text: &str) {
    if dst.is_empty() {
        return;
    }
    let mut used = 0;
    for ch in text.chars() {
        if ch == '\0' || used + ch.len_utf16() >= dst.len() {
            break;
        }
        used += ch.encode_utf16(&mut dst[used..]).len();
    }
    dst[used] = 0;
}

impl Lang {
    pub fn status(self, status: Status) -> &'static str {
        if self == Lang::Ja {
            return status.label();
        }
        use Status::*;
        match status {
            Starting => "Starting",
            Setup => "Setup required: enter your client ID",
            InvalidConfig => "Invalid settings",
            Waiting => "Waiting for Discord",
            Ready => "Ready",
            Recording => "Recording (auto-mute unconfirmed)",
            Muted => "Automatically muted",
            Paused => "Paused",
            RestoreUnconfirmed => "Could not confirm mute restoration",
            Reauthorize => "Discord authorization required",
            LogUnavailable => "Cannot open the Soniox log",
            RegistryError => "Could not change startup settings",
            CommandError => "Mute command failed",
        }
    }
    pub fn tooltip(self, status: Status) -> String {
        format!("Dictation Discord Mute - {}", self.status(status))
    }
}

macro_rules! translations {
    ($($key:ident => $ja:literal, $en:literal;)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Text { $($key,)+ }
        impl Lang {
            pub fn text(self, key: Text) -> &'static str {
                let (ja,en) = match key { $(Text::$key => ($ja,$en),)+ };
                match self { Lang::Ja => ja, Lang::En => en }
            }
        }
        #[cfg(test)]
        const ALL: &[Text] = &[$(Text::$key,)+];
    };
}

translations! {
    Pause => "一時停止（自動ミュートを解除）", "Pause and release auto-mute";
    Resume => "再開", "Resume";
    Settings => "設定", "Settings";
    OpenConfig => "設定ファイルを開く", "Open configuration file";
    Reload => "設定を再読み込み", "Reload settings";
    OpenLog => "ログファイルを開く", "Open log";
    Login => "Discord 再認証", "Reauthorize Discord";
    Autostart => "Windows 起動時に自動起動", "Start with Windows";
    Exit => "終了", "Exit";
    Warning => "警告履歴・ミュート復元未確認", "Warning: mute restoration unconfirmed";
    Setup => "初回設定", "Initial setup";
    ClientId => "Discord クライアント ID", "Discord client ID";
    Portal => "Discord 開発者ポータルを開く", "Open Discord Developer Portal";
    Connect => "保存して接続", "Save and connect";
    Authorizing => "Discord で承認してください。", "Approve the request in Discord.";
    Detector => "録音の検出方法", "Recording detection";
    Wasapi => "マイクの使用状況", "Microphone activity";
    SonioxLog => "Soniox ログ", "Soniox log";
    WatchProcesses => "監視するアプリ", "Apps to monitor";
    Presets => "プリセット", "Presets";
    Executable => "実行ファイル名", "Executable name";
    Add => "追加", "Add";
    Remove => "削除", "Remove";
    Detect => "検出を開始", "Start detection";
    Stop => "検出を停止", "Stop detection";
    Instructions => "音声入力を開始してから停止してください。", "Start dictation, then stop it.";
    Confirmed => "確認済み", "Confirmed";
    ActiveNow => "マイクを使用中", "Using the microphone";
    StoppedUnconfirmed => "停止中（未確認）", "Stopped (unconfirmed)";
    Delay => "ミュート解除までの時間（ミリ秒）", "Unmute delay (ms)";
    Save => "保存", "Save";
    Cancel => "キャンセル", "Cancel";
    Close => "閉じる", "Close";
    InvalidClientId => "クライアント ID を確認してください。", "Check the client ID.";
    InvalidProcess => "監視できる実行ファイル名を入力してください。", "Enter a supported executable name.";
    Duplicate => "このアプリは登録済みです。", "This app is already listed.";
    Limit => "登録できるアプリは64件までです。", "You can add up to 64 apps.";
    InvalidConfig => "設定を読み込めません。内容を確認してください。", "Could not load settings. Check the configuration file.";
    SaveFailed => "設定を保存できませんでした。", "Could not save settings.";
    ProbeFailed => "マイクの使用状況を取得できませんでした。", "Could not detect microphone activity.";
    ReplaceStartup => "別の場所のアプリが自動起動に登録されています。登録を変更しますか？", "A different copy is registered at startup. Replace it?";
    TempWarning => "一時フォルダーから実行中です。自動起動を設定する前にアプリを移動してください。", "Move the app out of the temporary folder before enabling startup.";
    AlreadyRunning => "起動済み、または単一起動を確認できません。", "The app is already running or could not verify single-instance startup.";
    Integrity => "Medium 以上の整合性レベルが必要です。", "Medium or higher integrity is required.";
    StartupFailed => "設定ファイル、保存先、録音デバイスの状態を確認してください。", "Check the configuration file, storage folder and recording devices.";
    Discard => "保存せずに閉じますか？", "Close without saving?";
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_copy_keeps_whole_scalars_and_terminates() {
        copy_utf16_bounded(&mut [], "a");
        for (len, expected) in [(1, ""), (2, "字"), (3, "字"), (4, "字🎙"), (5, "字🎙a")] {
            let mut buf = vec![1; len];
            copy_utf16_bounded(&mut buf, "字🎙ab");
            let end = buf.iter().position(|u| *u == 0).unwrap();
            assert_eq!(String::from_utf16(&buf[..end]).unwrap(), expected);
        }
    }
    #[test]
    fn tray_strings_fit_including_terminator() {
        use Status::*;
        for lang in [Lang::Ja, Lang::En] {
            for s in [
                Starting,
                Setup,
                InvalidConfig,
                Waiting,
                Ready,
                Recording,
                Muted,
                Paused,
                RestoreUnconfirmed,
                Reauthorize,
                LogUnavailable,
                RegistryError,
                CommandError,
            ] {
                assert!(lang.tooltip(s).encode_utf16().count() <= 127);
            }
            for &key in ALL {
                assert!((1..=255).contains(&lang.text(key).encode_utf16().count()));
            }
        }
    }
}
