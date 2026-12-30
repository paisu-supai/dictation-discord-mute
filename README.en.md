# Dictation Discord Mute

[日本語](README.md) · [MIT license](LICENSE)

On Windows 10 and 11, this tray app mutes your microphone in a Discord desktop call when you start dictating. It only unmutes if it can confirm that it muted you in the same call. An existing manual mute stays in place. If you unmute by hand during dictation, the app waits for the next recording before muting again.

**Others may hear the first part of your sentence.** Mute manually before saying anything private.

## Download and launch

1. [Download the Windows x64 ZIP](https://github.com/paisu-supai/dictation-discord-mute/releases/latest/download/dictation-discord-mute.zip).
2. Right-click the ZIP, choose **Extract All** and keep the extracted folder in a permanent location. Avoid running the app inside the ZIP or from Temp.
3. Start the Discord desktop app, then open `dictation-discord-mute.exe` in the extracted folder. Settings opens automatically on first launch.

The executable is unsigned, so Windows SmartScreen may display a warning. Before running it, verify that you downloaded the ZIP from [paisu-supai/dictation-discord-mute](https://github.com/paisu-supai/dictation-discord-mute/releases/latest). Open `SHA256SUMS.txt` from the same release. In PowerShell, run the following command in the download folder and compare the `Hash` value with the one in the file. If they differ, do not run the app.

```powershell
Get-FileHash .\dictation-discord-mute.zip -Algorithm SHA256
```

## Set up in three steps

1. **Choose your dictation app.** Under WASAPI, click **Start mic detection**, then start and stop dictation once. Select the **Confirmed** row and click **Add selected**. Skip this if the app is already listed under **Apps to monitor**. Remove any apps you don't want to watch.
2. **Register a personal Discord application.** Open the [Discord Developer Portal](https://discord.com/developers/applications) from Settings and create an application. Under OAuth2, enable Public Client, register `https://127.0.0.1` as a redirect URI and save. You can copy the URI from Settings.
3. **Connect to Discord.** Paste the Application ID into Settings and click **Save and connect**. Do not enter your Client Secret. Approve the request in Discord and check that the status changes to **Ready**.

Join an empty voice channel. Start and stop dictation and check that Discord's mute indicator turns on and off. If the app reports that it couldn't confirm mute restoration, check your microphone in Discord.

Closing Settings leaves the tray app running. Double-click the tray icon or right-click and choose **Settings...** to open it again. Changes wait for recording, mute restoration and authorization to finish. If settings can't load or detection fails to start, check the message at the top of the window. Saving replaces the configuration file.

## Detection and mute controls

- WASAPI monitors all active capture devices. If an app is already using the microphone at startup, stop it once before testing. Apps that keep the microphone open between phrases may prevent detection of individual recordings. Monitoring a browser or `svchost.exe` can trigger a mute when another tab or service uses the microphone.
- Select **Soniox log** to distinguish dictation from Smart Scribe. The app watches for new recording start and stop entries in the log.
- **RPC direct control** is recommended. If Discord denies write access, select **Read RPC and send a key** (`rpc_read_keybind`). Assign the same key to Toggle Mute in Discord. Other apps may receive the keystroke, so choose an unused key from F13–F24.

## Storage and removal

The app reads capture session metadata without collecting audio samples. It never saves or sends speech transcripts from Soniox logs.

1. If enabled, uncheck **Start with Windows** in Settings and click **Save and connect**.
2. Choose **Exit** from the tray menu and delete the extracted folder.
3. To remove settings, delete `%APPDATA%\dictation-discord-mute\config.toml`. To remove `app.log` and authentication state, delete `%LOCALAPPDATA%\dictation-discord-mute\`.
4. To remove refresh tokens, open Windows Credentials in Windows Credential Manager and remove `dictation-discord-mute:discord-rpc-refresh-token:v1:<client_id>` for each ID you used.

## For developers

### Build and run diagnostics

Install Rust with the MSVC toolchain and the Visual Studio C++ build tools. Open PowerShell in the repository root. Run `.\scripts\package.ps1` to create the release ZIP and checksum.

```powershell
cargo build --release -j 2 --locked
$exe = ".\target\release\dictation-discord-mute.exe"
Start-Process $exe -ArgumentList '--probe-wasapi' -NoNewWindow -Wait
```

Start and stop dictation. Look for an executable that switches from `Active` to `Inactive` or `Expired`. Shared sessions marked `(multi-process)` are excluded. For one JSON object per notification, use `-ArgumentList '--probe-wasapi','--json'`. The probe runs alongside the tray app without reading your configuration or credentials. Press Ctrl+C to stop.

To test RPC, exit the tray app and run `Start-Process $exe -ArgumentList '--probe-rpc' -NoNewWindow -Wait`. Use `mute` and `release` in an empty call, then `quit`. [Local RPC access for unapproved apps](https://docs.discord.com/developers/topics/rpc#restrictions) is limited to the owner and up to 50 testers.

An earlier build with the Soniox log detector measured 21.3 ms on one machine. The delay from WASAPI detection to Discord's mute change is unmeasured.

For a local installation, exit the tray app and run `.\scripts\install-local.ps1`. It verifies the staged copy's hash and runs `--check-integrity` to check for Medium integrity or higher before replacing the executable in `%LOCALAPPDATA%\Programs\dictation-discord-mute\`.

### Edit config.toml manually

Choose **Open configuration file** from the tray menu, edit the file, save it and choose **Reload settings**. Put your numeric Application ID between the quotes in `client_id`. An empty ID disables the connection.

```toml
detector = "wasapi"
mode = "rpc"
unmute_delay_ms = 100

[wasapi]
watch_processes = ["TextInputHost.exe"]

[soniox]
log_path = ""
poll_interval_ms = 15

[discord_rpc]
client_id = ""

[keybind]
toggle_mute = "F24"
```

Set `watch_processes` to 1–64 executable names. ASCII case and the `.exe` suffix are optional. Internal ASCII spaces are allowed as in `Wispr Flow.exe`. Leading or trailing spaces, other whitespace, control characters, paths and Discord executables are invalid. When several sessions are active, the release delay starts after the last one stops. Set `unmute_delay_ms` to 0–5000 milliseconds.

For `detector = "soniox_log"`, omit `log_path` or leave it empty to use `%LOCALAPPDATA%\com.soniox.sonioxdesktop\logs\Soniox.log`. Custom paths must be absolute. Set `poll_interval_ms` to 10–500 milliseconds (default 15).

Both modes use `rpc` and `rpc.voice.read`. The default `rpc` mode also requests `rpc.voice.write`. For `mode = "rpc_read_keybind"`, set `toggle_mute` to F1–F24 (default F24).
