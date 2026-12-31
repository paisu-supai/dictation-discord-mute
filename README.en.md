# HushCord

[日本語](README.md) · [MIT license](LICENSE) · [View with images on GitHub](https://github.com/paisu-supai/hushcord/blob/main/README.en.md)

On Windows 10 and 11, this tray app mutes your microphone in a Discord desktop call when you start dictating. It only unmutes if it can confirm that it muted you in the same call. An existing manual mute stays in place. If you unmute by hand during dictation, the app waits for the next recording before muting again.

HushCord is an independent open-source tool and is not affiliated with Discord Inc.

**Others may hear the first part of your sentence.** Mute manually before saying anything private.

## Get started in three steps

If you're [upgrading from an earlier version](#upgrading-from-an-earlier-version), read the migration instructions before starting HushCord.

1. Download the [Windows x64 ZIP](https://github.com/paisu-supai/hushcord/releases/latest/download/hushcord-windows-x64.zip) and [verify the source and hash](#windows-smartscreen-and-how-to-verify-the-zip).
2. Right-click the ZIP, choose **Extract All** and pick a folder you plan to keep. Start the Discord desktop app, then open `hushcord.exe` in the extracted folder.
3. For a new installation, Settings opens automatically. Choose your dictation app in [Step 1](#1-choose-your-dictation-app) on the left, enter your Client ID in [Step 2](#2-register-a-personal-discord-application) on the right and click **Save and connect**.

![Initial setup window](docs/setup-overview.png)

## Windows SmartScreen and how to verify the ZIP

The executable is unsigned, so Windows Defender SmartScreen may show "Windows protected your PC" on first launch. Check the ZIP before running the app, even if you don't see a warning.

1. On the [GitHub release page](https://github.com/paisu-supai/hushcord/releases/latest), check that the repository is `paisu-supai/hushcord`. Under **Assets**, download [SHA256SUMS.txt](https://github.com/paisu-supai/hushcord/releases/latest/download/SHA256SUMS.txt) from the same release as the ZIP.
2. In File Explorer, open the folder where you saved the ZIP. Type `powershell` in the address bar and press Enter. Run this command in PowerShell.

   ```powershell
   Get-FileHash .\hushcord-windows-x64.zip -Algorithm SHA256 | Format-List Hash
   ```

3. Open `SHA256SUMS.txt` in Notepad. Compare the entire `Hash` value from PowerShell with the string to the left of `hushcord-windows-x64.zip`. **If you can't verify the source or confirm that the hashes match, do not run the app.**

Don't run the app inside the ZIP or from Temp. If SmartScreen displays a warning, choose **More info** followed by **Run anyway** only if you've verified the source and the hashes match. Keep Windows security protections enabled.

On Windows 11, Smart App Control may block the unsigned executable when set to **On**. If it does, you'll need to [build from source](#build-and-run-diagnostics). Your Windows settings may also prevent a local build from running.

## Upgrading from an earlier version

If you're upgrading from `dictation-discord-mute` v0.1 or v0.2, exit the old app before starting HushCord. You don't need to edit the configuration by hand.

On first launch, if `%APPDATA%\hushcord\config.toml` doesn't exist, HushCord automatically copies `%APPDATA%\dictation-discord-mute\config.toml` and the authentication state (`auth-state.json`) for each Client ID. It leaves the original files intact and skips any authentication files already in the new location.

If you used `detector = "soniox_log"`, HushCord automatically monitors `soniox.exe` when it loads your settings. It ignores the old log settings and writes the new format to HushCord's configuration file when you save in Settings.

If Windows Credential Manager has no HushCord refresh token for your Client ID, HushCord reads `dictation-discord-mute:discord-rpc-refresh-token:v1:<client_id>` without changing it. The next time HushCord saves or refreshes the token, it writes to `hushcord:discord-rpc-refresh-token:v1:<client_id>`.

If the old app started with Windows, check **Start with Windows** in HushCord's Settings and click **Save and connect**. HushCord registers `HushCord` first, then removes the old `DictationDiscordMute` entry so Windows won't start both apps.

## First-time setup and testing

### 1. Choose your dictation app

1. On the left side of Settings, click **Start mic detection**.
2. Start and stop dictation once in the app you normally use.
3. Select the row marked **Confirmed** and click **Add selected**. Skip this step if the app is already under **Apps to monitor**. Select any app you don't want to monitor and click **Remove**.

### 2. Register a personal Discord application

You'll need a Client ID for **Step 2. Connect to Discord** on the right side of Settings. HushCord uses local RPC to control the Discord desktop app. Register your own application because Discord limits [local RPC access](https://docs.discord.com/developers/topics/rpc#restrictions) for unapproved apps to the owner and up to 50 testers.

![Discord Developer Portal setup guide](docs/discord-portal-guide.png)

1. In Settings, click **Open Discord Developer Portal** and sign in to the [portal](https://discord.com/developers/applications) with your Discord account.
2. Click **New Application** (新しいアプリケーション) in the upper right. Enter a name such as `my-hushcord` and click **Create** (作成). Discord rejects names containing `Discord`.
3. Select **OAuth2** in the left menu. Turn on **Public Client** (公開クライアント) and click **Save Changes** (変更を保存).
4. Under **Redirects** (リダイレクト), click **Add Redirect** (他を追加). In Settings, click **Copy https://127.0.0.1**. Paste `https://127.0.0.1` into the new field in the portal and click **Save Changes** (変更を保存).
5. Under **Client Information** (クライアント情報) at the top of the **OAuth2** page, copy the **Client ID** (クライアントID). Paste it into **Client ID (Application ID)** in Settings. It's the same number as **Application ID** under **General Information** (一般情報).

**Leave the Client Secret (クライアントシークレット) alone.** Never enter it in Settings or click **Reset Secret** (秘密をリセット).

### 3. Connect to Discord and check the mute indicator

1. Click **Save and connect** in Settings. The first time you connect, Discord desktop asks for permission to read and change your voice settings. Click **Authorize**.
2. Look for **Ready** at the top of Settings. The app uses a saved refresh token to reconnect automatically, so you normally only need to authorize it once.
3. Join an empty voice channel. Start dictating and check that Discord's mute indicator turns on. Stop dictating and check that it turns off. If the app reports that it couldn't confirm mute restoration, check your microphone in Discord.

Closing Settings leaves the tray app running. Double-click the tray icon or right-click and choose **Settings...** to open it again. Changes wait for recording, mute restoration and authorization to finish. If settings can't load or detection fails to start, check the message at the top of the window. Saving replaces the configuration file.

## Detection and mute controls

You can monitor several dictation apps at once, including Windows voice typing, Soniox, Wispr Flow, AquaVoice, Claude and ChatGPT. Repeat [Step 1](#1-choose-your-dictation-app) for each app you want to add to **Apps to monitor**.

The app uses WASAPI to monitor all active capture devices and detects microphone use by executable name. It can't distinguish dictation from other uses of the microphone within the same executable. For example, another Soniox feature or another browser tab can trigger a mute. If you monitor `svchost.exe`, another service can also trigger a mute when it uses the microphone.

If an app is already using the microphone at startup, stop it once before testing. Apps that keep the microphone open between phrases may prevent detection of individual recordings.

Click **Show advanced settings** in the lower left to change the keybind (`rpc_read_keybind`) and the unmute delay.

**RPC direct control** is recommended. If Discord denies write access, select **Read RPC and send a key**. Assign the same key to Toggle Mute in Discord. Other apps may receive the keystroke, so choose an unused key from F13–F24.

## What to expect and how to troubleshoot

### Others hear the first syllable

In a live Discord call using WASAPI for detection and RPC for mute control, Discord muted the mic 46.3 ms after dictation started and unmuted it 115.8 ms after dictation stopped. The latter includes the default 100 ms unmute delay.

Timing varies with your setup and the load on Discord. Mute manually before saying anything private.

Measured separately, WASAPI detection alone took 18.7 ms at the start of dictation and 20.6 ms at the end.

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

If you move the extracted folder after enabling startup, launch the app from its new location. Settings will show "Check to switch startup to this copy of HushCord." Check **Start with Windows** and click **Save and connect** to register the new location. Don't enable startup from a temporary folder such as Temp.

## Storage and removal

The app reads WASAPI capture session metadata without collecting audio samples.

If the app can't load a corrupted `config.toml`, clicking **Save and connect** backs up the original in the same folder under a name such as `config.toml.bak` before replacing it with the new settings.

1. If enabled, uncheck **Start with Windows** in Settings and click **Save and connect**.
2. Choose **Exit** from the tray menu and delete the extracted folder.
3. To remove settings, delete `%APPDATA%\hushcord\config.toml`. To remove `app.log` and authentication state, delete `%LOCALAPPDATA%\hushcord\`.
4. To remove refresh tokens, open Windows Credentials in Windows Credential Manager and remove `hushcord:discord-rpc-refresh-token:v1:<client_id>` for each ID you used. If you no longer need the old credentials, you can also remove `dictation-discord-mute:discord-rpc-refresh-token:v1:<client_id>`.

## For developers

### Build and run diagnostics

Install Rust with the MSVC toolchain and the Visual Studio C++ build tools. Open PowerShell in the repository root. Run `.\scripts\package.ps1` to create the release ZIP and checksum.

```powershell
cargo build --release -j 2 --locked
```

Open `target\release\hushcord.exe` to start the app normally. To check microphone detection on its own, run these commands in the same PowerShell window.

```powershell
$exe = ".\target\release\hushcord.exe"
Start-Process $exe -ArgumentList '--probe-wasapi' -NoNewWindow -Wait
```

Start and stop dictation. Look for an executable that switches from `Active` to `Inactive` or `Expired`. Shared sessions marked `(multi-process)` are excluded. For one JSON object per notification, use `-ArgumentList '--probe-wasapi','--json'`. The probe runs alongside the tray app without reading your configuration or credentials. Press Ctrl+C to stop.

To test RPC, exit the tray app and run `Start-Process $exe -ArgumentList '--probe-rpc' -NoNewWindow -Wait`. Use `mute` and `release` in an empty call, then `quit`.

For a local installation, exit the tray app and run `.\scripts\install-local.ps1`. It verifies the staged copy's hash and runs `--check-integrity` to check for Medium integrity or higher before replacing the executable in `%LOCALAPPDATA%\Programs\hushcord\`.

### Edit config.toml manually

Choose **Open configuration file** from the tray menu, edit the file, save it and choose **Reload settings**. Put your numeric Application ID between the quotes in `client_id`. An empty ID disables the connection.

```toml
mode = "rpc"
unmute_delay_ms = 100

[wasapi]
watch_processes = ["TextInputHost.exe"]

[discord_rpc]
client_id = ""

[keybind]
toggle_mute = "F24"
```

Set `watch_processes` to 1–64 executable names. ASCII case and the `.exe` suffix are optional. Internal ASCII spaces are allowed as in `Wispr Flow.exe`. Leading or trailing spaces, other whitespace, control characters, paths and Discord executables are invalid. When several sessions are active, the release delay starts after the last one stops. Set `unmute_delay_ms` to 0–5000 milliseconds.

Both modes use `rpc` and `rpc.voice.read`. The default `rpc` mode also requests `rpc.voice.write`. For `mode = "rpc_read_keybind"`, set `toggle_mute` to F1–F24 (default F24).
