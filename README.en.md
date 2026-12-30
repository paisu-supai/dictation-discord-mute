# Dictation Discord Mute

[日本語](README.md) · [MIT license](LICENSE)

On Windows 10 and 11, this tray app mutes your microphone in a Discord desktop call when you start dictating. It only unmutes if it can confirm that it muted you in the same call. An existing manual mute stays in place. If you unmute by hand during dictation, the app waits for the next recording before muting again.

**Other people may hear the start of your sentence.** Mute manually before speaking about anything private. An earlier build with the Soniox log detector measured 21.3 ms on one machine. We haven't measured the delay from WASAPI detection to Discord's mute change in this release.

## Build and install

Install Rust with the MSVC toolchain and the Visual Studio C++ build tools. Open PowerShell in the repository root. For updates, exit the tray app first (終了).

```powershell
cargo build --release -j 2 --locked
.\scripts\install-local.ps1
$exe = "$env:LOCALAPPDATA\Programs\dictation-discord-mute\dictation-discord-mute.exe"
```

The installer checks the staged copy against the original hash and runs `--check-integrity` before replacing the executable. Use the installed copy. It needs Medium integrity or higher.

For distribution, remap source paths in both Rust and C dependencies. Run this example in a fresh PowerShell session and check the binary for local paths before publishing.

```powershell
$env:CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$env:USERPROFILE=/home/builder"
$env:CFLAGS="/experimental:deterministic /pathmap:$env:USERPROFILE=X:"
cargo build --release -j 2 --locked
```

## Find the microphone process

```powershell
Start-Process $exe -ArgumentList '--probe-wasapi' -NoNewWindow -Wait
```

Start and stop dictating. Look for an executable that switches from `Active` to `Inactive` or `Expired`. Copy its name and press Ctrl+C to exit. For one JSON object per notification, use `-ArgumentList '--probe-wasapi','--json'`. The probe runs alongside the tray app without reading your configuration or credentials or connecting to Discord.

`TextInputHost.exe` is an example. Your system may use a different process. Watching `svchost.exe` or a browser can trigger a mute when another service or tab uses the microphone. Shared sessions marked `(multi-process)` are excluded.

WASAPI watches all active capture devices. A session already active at startup has to stop once before it counts. If your app keeps its microphone open between phrases, the detector can't tell when dictation starts or stops.

## Connect Discord

1. Create your own application in the [Discord Developer Portal](https://discord.com/developers/applications). Enable Public Client under OAuth2 and add `https://127.0.0.1` as a redirect URI. You don't need a Client Secret. [Local RPC access for unapproved apps](https://docs.discord.com/developers/topics/rpc#restrictions) is limited to the owner and up to 50 testers.
2. Open Discord and run `Start-Process $exe`. Right-click the tray icon and choose 設定ファイルを開く to open `%APPDATA%\dictation-discord-mute\config.toml`.
3. Edit the existing entries below. Put your Application ID between the quotes in `client_id`. An empty ID disables the Discord connection. Keep `detector` above the first section heading.

```toml
detector = "wasapi"
mode = "rpc"
unmute_delay_ms = 100

[wasapi]
watch_processes = ["TextInputHost.exe"]

[discord_rpc]
client_id = ""
```

4. Leave the other sections in place, save the file and choose 設定を再読み込み to reload. Authorize the app in Discord. Try dictating in an empty call and check that the mute indicator turns on and off.

## Choose a detector and mute control

Set `watch_processes` to 1–64 executable names. ASCII case and the `.exe` suffix are optional. Names may contain internal ASCII spaces as in `Wispr Flow.exe`, but leading or trailing spaces, other whitespace, control characters, paths and Discord executables are invalid. When several sessions are active, the release delay starts after the last one stops. Set `unmute_delay_ms` to 0–5000 milliseconds.

To distinguish Soniox dictation from Smart Scribe, use `detector = "soniox_log"`. The app follows new entries in the Soniox log. In `[soniox]`, omit `log_path` or leave it empty to use `%LOCALAPPDATA%\com.soniox.sonioxdesktop\logs\Soniox.log`. Custom paths must be absolute. Set `poll_interval_ms` to 10–500 milliseconds (default 15).

Both control modes use `rpc` and `rpc.voice.read`. The default `rpc` mode also requests `rpc.voice.write`. If Discord denies write access, set `mode = "rpc_read_keybind"` and bind Toggle Mute in Discord to the same key as `toggle_mute` in `[keybind]` (F1–F24, default F24). Avoid keys assigned to other actions.

Reload waits for recording, mute changes and authentication to finish. If you see ミュート復元未確認, check your microphone in Discord. To test RPC separately, exit the tray app and run `Start-Process $exe -ArgumentList '--probe-rpc' -NoNewWindow -Wait`. Use `mute` and `release` in an empty call, then `quit`.

## Privacy and removal

The app reads capture session metadata without collecting audio samples. It never saves or sends speech transcripts from Soniox logs. Diagnostic messages in `app.log` and authentication state live in `%LOCALAPPDATA%\dictation-discord-mute\`. Windows Credential Manager stores refresh tokens.

1. Uncheck Windows 起動時に自動起動 in the tray menu to disable startup, then choose 終了.
2. In Credential Manager, open Windows Credentials and remove `dictation-discord-mute:discord-rpc-refresh-token:v1:<client_id>` for each ID you used.
3. Delete `%LOCALAPPDATA%\Programs\dictation-discord-mute\`, `%APPDATA%\dictation-discord-mute\` and `%LOCALAPPDATA%\dictation-discord-mute\`.
