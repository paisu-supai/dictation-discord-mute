# HushCord

[日本語](README.md) | **English** · [Demo video](https://github.com/paisu-supai/hushcord/blob/main/docs/demo.mp4) · [MIT license](LICENSE) · [View with images on GitHub](https://github.com/paisu-supai/hushcord/blob/main/README.en.md)

This English version was translated from the Japanese README by PLaMo 3 Translate 2B, and then corrected where it was wrong.

When you start dictation on Windows 10 or 11, HushCord mutes your microphone in the Discord desktop app during a call. Once you've finished dictating, HushCord only unmutes it if it can confirm that it muted you in the same call. If you manually muted it beforehand, it will remain muted. If you unmute it manually while dictating, HushCord won't automatically mute you again until your next dictation session.

HushCord is an independent, open-source tool with no affiliation with Discord.

**Others on the call may briefly hear you when you start speaking.** When speaking about something you don't want them to hear, manually mute yourself first.

## 3 Steps from Download to Connection

1. Download the [Windows x64 ZIP](https://github.com/paisu-supai/hushcord/releases/latest/download/hushcord-windows-x64.zip).
2. Right-click the ZIP file and select "Extract All" to extract the files to a folder you'll use in the future. Launch the Discord desktop app, then open `hushcord.exe` in the extracted folder.
3. The first time you use the app, the settings screen will open automatically. Select a dictation app in [Step 1](#1-choose-your-dictation-app) on the left, and enter your Client ID in [Step 2](#2-register-a-personal-discord-application) on the right. Finally, click [Save and connect](#3-connect-to-discord-and-test-muting) at the bottom of the screen.

![Initial Setup Screen](docs/setup-overview.png)

The distributed version of HushCord is not digitally signed, which may cause a SmartScreen warning upon first launch. You can launch it by selecting "More info" → "Run anyway".
The ZIP hash can be verified against [SHA256SUMS.txt](https://github.com/paisu-supai/hushcord/releases/latest/download/SHA256SUMS.txt) on the [releases page](https://github.com/paisu-supai/hushcord/releases/latest).
If Smart App Control is enabled in Windows 11, you must [build from source](#build-from-source-and-test).

## Initial Setup and Testing

### 1. Choose your dictation app

1. On the left side of the settings screen, click "Start mic detection".
2. In the app you usually use, turn dictation on once and then off.
3. Select the row marked "Confirmed" and click "Add selected". If the app is already in "Apps to monitor", you don't need to add it again. For apps you don't use, select them from the list and click "Remove".

To add an app without using mic detection, click any of the buttons for `TextInputHost.exe`, `soniox.exe`, `Wispr Flow.exe`, or `AquaVoice.exe` under "Apps to monitor" in the bottom-left corner of the screen. You can also enter a name in the "Executable name" field and click "Add".

### 2. Register a personal Discord application

What you need for "Step 2. Connect to Discord" on the right side of the settings screen is your own app's Client ID. For an unreviewed app, [local RPC](https://docs.discord.com/developers/topics/rpc#restrictions) for controlling the Discord desktop app is restricted to the app owner and up to 50 testers. That's why each user creates a personal app.

![App Registration Procedure on the Discord Developer Portal](docs/discord-portal-guide.png)

Click "Open Discord Developer Portal" in the settings screen, then log in to the [Discord Developer Portal](https://discord.com/developers/applications) using your Discord account. Follow steps ①–⑤ in the image.

1. Click "New Application" in the top right, enter a name of your choice (such as `my-hushcord`), and click "Create". Including `Discord` in the name will result in an error during creation.
2. Open "OAuth2" in the left menu.
3. Turn on "Public Client" and click "Save Changes" at the bottom of the screen.
4. Under "Redirects", click "Add Redirect". In the settings screen, click "Copy https://127.0.0.1", paste `https://127.0.0.1` into the portal input field, and click "Save Changes".
5. Copy the "Client ID" from "Client Information" at the top of the "OAuth2" screen, and paste it into the "Client ID (Application ID)" field on the settings screen. This is the same number as the "Application ID" under "General Information".

**Do not touch "Client Secret" or enter it on the settings screen.** Do not click "Reset Secret" either.

### 3. Connect to Discord and test muting

1. In the settings screen, click "Save and connect". The first time, the Discord desktop app will prompt you to allow HushCord to read and modify your voice settings. Click "Authorize".
2. Connection is complete once "Ready" appears at the top of the settings screen. From now on, the saved refresh token will be used for automatic connection, so you typically won't need to authenticate every time.
3. Start and stop dictation in a voice channel where no one else is present. Check Discord's microphone icon to confirm that it mutes and unmutes. If "Could not confirm mute restoration" appears, check the status in Discord as well.

The app remains running even if you close the settings screen. To reopen it, double-click the system tray icon or right-click and select "Settings...".

HushCord defers applying settings while recording, unmuting, or waiting for authorization. If settings cannot be loaded or microphone detection cannot begin, please check the guidance at the top of the screen. The settings file will be overwritten when you click "Save and connect".

## Detection and Mute Settings

You can monitor multiple dictation apps at once, including Windows voice typing, Soniox, Wispr Flow, AquaVoice, Claude, Codex, and Antigravity. Add each app to "Apps to monitor" by following [Step 1](#1-choose-your-dictation-app).

This app monitors all active recording devices via WASAPI and detects microphone usage for each executable filename. When the same executable is used, it cannot distinguish between dictation and other uses. For example, Discord may be muted even when the microphone is used in another Soniox feature or another browser tab. Registering `svchost.exe` allows the app to respond when another service uses the microphone.

For apps that were already using the microphone at startup, please stop them before trying. If an app keeps the microphone open, HushCord cannot tell when dictation starts or stops.

Typically, "RPC direct control (recommended)" is used, so no keybinding configuration is necessary. Clicking "Show advanced settings" in the bottom-left corner of the settings screen allows you to change how HushCord mutes the microphone and the wait time before unmuting.

If you cannot authorize write access to Discord, select "Read RPC and send a key" (`rpc_read_keybind`). Use HushCord to select an unused key from F1–F24, and register the same key for Discord's "Toggle Mute". The default is F24.

F13–F24 are Windows extended function keys (virtual keys) that do not have physical keys on standard keyboards. To avoid accidental inputs in other apps, we recommend using F13–F24, as they are less likely to overlap with shortcuts.

If your keyboard only has keys up to F12, you can choose any of F1–F12 that you aren't using elsewhere. If you select a key from F13–F24, use a macro key or a tool that sends virtual keystrokes to enter it when setting up the keybind in Discord.

## Common Issues and Solutions

### Others hear the first syllable

We measured the delay when dictation was detected via WASAPI and the microphone was controlled via RPC in an actual Discord call. It took 46.3 ms from the time dictation began until the microphone was muted, and 115.8 ms from the time dictation stopped until the microphone was unmuted. The unmute delay includes the default wait time of 100 ms.

Delays vary depending on the environment and Discord's load. When discussing topics you don't want others to hear, please mute yourself manually first.

WASAPI alone took 18.7 ms to detect the start of dictation and 20.6 ms to detect the end.

### Still stuck on "Waiting for Discord"

1. Check if the Discord desktop app is running. You cannot connect to the browser version.
2. If you repeatedly save or reconnect within a short period, Discord's limits may cause the connection to take 10 seconds or more. If you wait a moment without saving again, it will reconnect automatically.
3. If there are no changes, verify that only the "Client ID" number is entered in the `client_id` field. Do not use the "Client Secret". Also, ensure that "Public Client" is enabled under "OAuth2" in the portal and that `https://127.0.0.1` is saved in "Redirects".

### Microphone detection does not show "Confirmed"

If you were using the microphone before starting detection, stop dictation first. Start and stop dictation again during detection. If both are detected, the status will change to "Confirmed".

If NVIDIA Broadcast, OBS, or apps that record continuously leave the microphone open, those apps will remain marked as "Active" or "Unconfirmed", and HushCord cannot detect when dictation starts or stops.

### The status shows "Recording (auto-mute unconfirmed)"

This message appears when you start dictation while not on a call or while already manually muted. Discord's mute status remains unchanged. HushCord will not automatically mute or unmute while your speakers are muted (Deafen). If you manually unmute while dictating, HushCord will not mute you again until your next dictation session.

### Automatic startup after moving the folder

If you move the destination folder after registering for auto-start, please launch the app from the new location. The settings screen will display "Check to switch startup to this copy of HushCord."

Check "Start with Windows" and click "Save and connect" to use the current location for startup. Do not register auto-start from the temporary folder (Temp).

## Storage and Uninstallation

This app does not retrieve audio samples from WASAPI.

When `config.toml` is corrupted and cannot be loaded, clicking "Save and connect" will back up the original file in the same folder—using a name such as `config.toml.bak`—and then replace it with the new settings.

1. If Autostart is enabled, uncheck "Start with Windows" in the settings screen and click "Save and connect".
2. Select "Exit" from the system tray menu and delete the extracted folder.
3. To remove the configuration as well, delete `%APPDATA%\hushcord\config.toml`. The diagnostic `app.log` and authentication status are located in `%LOCALAPPDATA%\hushcord\`. If unnecessary, delete this folder as well.
4. To remove the refresh token, delete `hushcord:discord-rpc-refresh-token:v1:<client_id>` under "Windows Credentials" in Windows Credential Manager for each ID you used.

## For Developers

### Build from source and test

Prepare the Rust MSVC toolchain and the Visual Studio C++ Build Tools, then open PowerShell in the repository root. You can create the distribution ZIP and checksums with `.\scripts\package.ps1`.

```powershell
cargo build --release -j 2 --locked
```

For a normal startup, open `target\release\hushcord.exe`. To check for microphone detection only, run the following command in the same PowerShell window:

```powershell
$exe = ".\target\release\hushcord.exe"
Start-Process $exe -ArgumentList '--probe-wasapi' -NoNewWindow -Wait
```

Try dictation and observe the process as it changes from `Active` to `Inactive` or `Expired`. Shared sessions displaying `(multi-process)` are excluded. Use `-ArgumentList '--probe-wasapi','--json'` to display one line of JSON per notification. This probe can run while the tray app is running and does not read settings or credentials. Press Ctrl+C to exit.

To probe communication with Discord, close the resident instance and run `Start-Process $exe -ArgumentList '--probe-rpc' -NoNewWindow -Wait`. Try `mute` and `release` in a call with no one else present, then exit using `quit`.

To install the built app locally, first select "Exit" from the tray and run `.\scripts\install-local.ps1`. The script verifies the hashes before and after copying and passes `--check-integrity` to the temporary executable to check if the integrity level is Medium or higher. Once both checks pass, it replaces the executable in `%LOCALAPPDATA%\Programs\hushcord\`.

### Manual editing of config.toml

Edit the file via "Open configuration file" in the tray, then select "Reload settings" after saving. Enter the numeric Application ID in `client_id` enclosed in quotes. It will not connect while the field is empty.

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

Specify 1–64 executable filenames for `watch_processes`. Case is ignored, and `.exe` can be omitted. ASCII spaces can be used within the name, such as `Wispr Flow.exe`, but leading or trailing spaces, other whitespace, control characters, paths, or the Discord executable name cannot be specified. If multiple targets use the microphone, HushCord waits until all of them stop using it, then unmutes after `unmute_delay_ms` (0–5000 milliseconds).

Both modes require Discord's `rpc` and `rpc.voice.read`. With `mode = "rpc"`, `rpc.voice.write` is also used. With `mode = "rpc_read_keybind"`, set `toggle_mute` to a key from F1–F24. The default is F24.
