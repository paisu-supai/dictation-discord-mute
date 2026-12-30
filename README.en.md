# Dictation Discord Mute

[日本語](README.md) · [MIT license](LICENSE)

On Windows 10 and 11, this tray app mutes your microphone in a Discord desktop call when you start dictating. It only unmutes if it can confirm that it muted you in the same call. An existing manual mute stays in place. If you unmute by hand during dictation, the app waits for the next recording before muting again.

**Others may hear the first part of your sentence.** Mute manually before saying anything private.

## Download and launch

### Check the source and the ZIP

1. Open the GitHub release page and check that the repository is [paisu-supai/dictation-discord-mute](https://github.com/paisu-supai/dictation-discord-mute/releases/latest).
2. Under **Assets**, download the [Windows x64 ZIP](https://github.com/paisu-supai/dictation-discord-mute/releases/latest/download/dictation-discord-mute.zip) and [SHA256SUMS.txt](https://github.com/paisu-supai/dictation-discord-mute/releases/latest/download/SHA256SUMS.txt) from the same release.
3. In File Explorer, open the folder where you saved the ZIP. Type `powershell` in the address bar and press Enter. Run this command in PowerShell.

   ```powershell
   Get-FileHash .\dictation-discord-mute.zip -Algorithm SHA256 | Format-List Hash
   ```

4. Open `SHA256SUMS.txt` in Notepad. Compare the entire `Hash` value from PowerShell with the string to the left of `dictation-discord-mute.zip`. **If you can't verify the source or the hashes don't match, do not run the app.**

### First launch and Windows warnings

Once you've verified the source and hash, right-click the ZIP and choose **Extract All**. Pick a folder you plan to keep. Don't run the app inside the ZIP or from Temp. Start the Discord desktop app, then open `dictation-discord-mute.exe` in the extracted folder.

The executable is unsigned, so Windows Defender SmartScreen may show "Windows protected your PC" on first launch. Choose **More info** followed by **Run anyway** only if you've verified the source and the hashes match. Keep Windows security protections enabled.

On Windows 11, Smart App Control may block the unsigned executable when set to **On**. If it does, you'll need to [build from source](#build-and-run-diagnostics). Your Windows settings may also prevent a local build from running.

## Set up in three steps

### 1. Choose your dictation app

1. Settings opens on first launch. Select **WASAPI (recommended)** and click **Start mic detection**.
2. Start and stop dictation once in the app you normally use.
3. Select the row marked **Confirmed** and click **Add selected**. Skip this step if the app is already under **Apps to monitor**. Select any app you don't want to monitor and click **Remove**.

### 2. Register a personal Discord application

Dictation Discord Mute uses local RPC to control the Discord desktop app. You'll need your own application because Discord limits [local RPC access](https://docs.discord.com/developers/topics/rpc#restrictions) for unapproved apps to the owner and up to 50 testers.

1. In Settings, click **Open Discord Developer Portal** and sign in to the [portal](https://discord.com/developers/applications) with your Discord account.
2. Click **New Application** in the upper right. Enter a name such as `dictation-auto-mute` and click **Create**. Discord rejects names containing `Discord`.
3. Select **OAuth2** in the left menu. Turn on **Public Client** and click **Save Changes**.
4. On the same page, find **Redirects** and click **Add Redirect**. In Settings, click **Copy https://127.0.0.1**. Paste `https://127.0.0.1` into the new field in the portal and click **Save Changes**.
5. Under **Client Information** at the top of the **OAuth2** page, copy the **Client ID**. Paste it into `Application ID (client_id)` in Settings. It's the same number as **Application ID** under **General Information**. **Do not enter the Client Secret or click Reset Secret.**

### 3. Connect to Discord and check the mute indicator

Click **Save and connect** in Settings. The first time you connect, Discord desktop asks for permission to read and change your voice settings. Click **Authorize** and look for **Ready** at the top of Settings. The app uses a saved refresh token to reconnect automatically, so you normally only need to authorize it once.

Join an empty voice channel. Start and stop dictation and check that Discord's mute indicator turns on and off. If the app reports that it couldn't confirm mute restoration, check your microphone in Discord.

Closing Settings leaves the tray app running. Double-click the tray icon or right-click and choose **Settings...** to open it again. Changes wait for recording, mute restoration and authorization to finish. If settings can't load or detection fails to start, check the message at the top of the window. Saving replaces the configuration file.

## Detection and mute controls

- WASAPI monitors all active capture devices. If an app is already using the microphone at startup, stop it once before testing. Apps that keep the microphone open between phrases may prevent detection of individual recordings. Monitoring a browser or `svchost.exe` can trigger a mute when another tab or service uses the microphone.
- Select **Soniox log** to distinguish dictation from Smart Scribe. The app watches for new recording start and stop entries in the log.
- **RPC direct control** is recommended. If Discord denies write access, select **Read RPC and send a key** (`rpc_read_keybind`). Assign the same key to Toggle Mute in Discord. Other apps may receive the keystroke, so choose an unused key from F13–F24.

## What to expect and how to troubleshoot

### Others hear the first syllable

In a live Discord call using WASAPI for detection and RPC for mute control, Discord muted the mic 46.3 ms after dictation started and unmuted it 115.8 ms after dictation stopped. The latter includes the default 100 ms unmute delay.

Timing varies with your setup and the load on Discord. Mute manually before saying anything private.

Measured separately, WASAPI detection alone took 18.7 ms at the start of dictation and 20.6 ms at the end. An earlier version that monitored the Soniox log took 21.3 ms to change the mute state in Discord.

### The status stays on "Waiting for Discord"

1. Check that the Discord desktop app is running. The app can't connect to Discord in a browser.
2. If you save or reconnect several times in quick succession, Discord's rate limits can delay the connection by 10 seconds or more. Give the app time to reconnect automatically without saving again.
3. If you're still waiting, check that `client_id` contains only the digits of your Client ID. Never paste the Client Secret. In the portal, open **OAuth2** and check that **Public Client** is on and `https://127.0.0.1` is saved under **Redirects**.

### Mic detection never shows "Confirmed"

If the app was already using the microphone when detection started, stop dictation first. Start and stop dictation again while detection is running. The row changes to **Confirmed** once the detector sees both events.

Apps such as NVIDIA Broadcast, OBS and continuous recorders may keep the microphone open. When they do, the row can stay **Active** or **Unconfirmed** because the detector can't tell when each recording starts or stops.

### The status says "Recording (auto-mute unconfirmed)"

If you start dictating outside a call or while already muted by hand, the app shows this status and leaves Discord's mute state alone. It also leaves the microphone alone while **Deafen** is on. If you unmute manually during dictation, the app won't mute you again until the next recording.

### Update startup after moving the folder

If you move the extracted folder after enabling startup, launch the app from its new location. Settings will show "Check to replace the other startup path with this copy." Check **Start with Windows** and click **Save and connect** to register the new location. Don't enable startup from a temporary folder such as Temp.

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
```

Open `target\release\dictation-discord-mute.exe` to start the app normally. To check microphone detection on its own, run these commands in the same PowerShell window.

```powershell
$exe = ".\target\release\dictation-discord-mute.exe"
Start-Process $exe -ArgumentList '--probe-wasapi' -NoNewWindow -Wait
```

Start and stop dictation. Look for an executable that switches from `Active` to `Inactive` or `Expired`. Shared sessions marked `(multi-process)` are excluded. For one JSON object per notification, use `-ArgumentList '--probe-wasapi','--json'`. The probe runs alongside the tray app without reading your configuration or credentials. Press Ctrl+C to stop.

To test RPC, exit the tray app and run `Start-Process $exe -ArgumentList '--probe-rpc' -NoNewWindow -Wait`. Use `mute` and `release` in an empty call, then `quit`.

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
