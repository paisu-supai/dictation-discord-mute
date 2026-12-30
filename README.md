# Dictation Discord Mute

[English](README.en.md) · [MIT ライセンス](LICENSE)

Windows 10 / 11 で音声入力を始めると、Discord デスクトップ版で通話中の自分のマイクをミュートします。入力が終わると、このアプリが同じ通話でミュートしたと確認できた場合だけ解除します。先に手動でミュートしていれば、そのままです。入力中に手動で解除すると、次の入力まで自動でミュートしません。

**話し始めの音声が相手に届くことがあります。** 聞かれたくない内容を話すときは、先に手動でミュートしてください。元のアプリが Soniox のログを監視したときの実測値は 21.3 ms です。WASAPI で検知してから Discord に反映されるまでの時間は未測定です。

## ビルドとインストール

Rust の MSVC ツールチェーンと Visual Studio の C++ ビルドツールを用意し、リポジトリのルートで PowerShell を開きます。更新するときは先にトレイの「終了」を選んでください。

```powershell
cargo build --release -j 2 --locked
.\scripts\install-local.ps1
$exe = "$env:LOCALAPPDATA\Programs\dictation-discord-mute\dictation-discord-mute.exe"
```

スクリプトはコピー前後のハッシュを照合し、仮の実行ファイルに `--check-integrity` を渡して整合性レベルが Medium 以上か確認します。両方の確認が済むと実行ファイルを置き換えます。

配布用のビルドでは Rust と C のコンパイラーが埋め込むユーザーフォルダーのパスを置き換えます。新しい PowerShell で次の例を実行し、配布前に実行ファイルに個人のパスが残っていないか確認してください。

```powershell
$env:CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$env:USERPROFILE=/home/builder"
$env:CFLAGS="/experimental:deterministic /pathmap:$env:USERPROFILE=X:"
cargo build --release -j 2 --locked
```

## マイクを使うプロセスの調べ方

```powershell
Start-Process $exe -ArgumentList '--probe-wasapi' -NoNewWindow -Wait
```

音声入力を一度試してください。表示が `Active` から `Inactive` または `Expired` に変わるプロセスの実行ファイル名を控え、Ctrl+C で終了します。`-ArgumentList '--probe-wasapi','--json'` にすると、通知ごとに JSON を 1 行表示します。常駐中も実行でき、設定や資格情報を読みません。Discord への接続も不要です。

- `TextInputHost.exe` は設定例です。実際の名前は環境によって異なります。`svchost.exe` やブラウザーを指定すると、別のサービスやタブがマイクを使ったときにも反応します。
- WASAPI はすべての有効な録音デバイスを監視します。起動時点ですでに `Active` のセッションはいったん停止してから監視対象になります。マイクを開いたままにするアプリでは入力の区切りを判別できません。`(multi-process)` と表示される共有セッションは対象外です。

## Discord と接続する

1. [Discord Developer Portal](https://discord.com/developers/applications) で自分用のアプリを作り、OAuth2 で Public Client を有効にします。リダイレクト URI に `https://127.0.0.1` を登録します。Client Secret は不要です。[未審査アプリのローカル RPC](https://docs.discord.com/developers/topics/rpc#restrictions) を使えるのは所有者本人と最大 50 人のテスターです。
2. Discord を起動し、PowerShell で `Start-Process $exe` を実行します。トレイの「設定ファイルを開く」で `%APPDATA%\dictation-discord-mute\config.toml` を開きます。
3. 既存の項目を次の例に沿って編集します。`client_id` には Developer Portal の Application ID を引用符で囲んで入れます。空欄の間は接続しません。`detector` は最初のセクション見出しより前に置いてください。

```toml
detector = "wasapi"
mode = "rpc"
unmute_delay_ms = 100

[wasapi]
watch_processes = ["TextInputHost.exe"]

[discord_rpc]
client_id = ""
```

4. 残りのセクションはそのままにして保存し、トレイの「設定を再読み込み」を選びます。Discord で認可したら、ほかの人がいない通話で音声入力を試し、ミュートと解除を確認してください。

## 検知と解除の設定

`watch_processes` には実行ファイル名を 1〜64 件指定します。英字の大小は区別せず、`.exe` は省略できます。`Wispr Flow.exe` のように名前の途中に半角スペースを使えますが、前後の空白や半角スペース以外の空白、制御文字、パス、Discord 本体の名前は指定できません。複数の対象がマイクを使うと、すべて停止してから `unmute_delay_ms`（0〜5000 ミリ秒）後に解除します。

Soniox の音声入力と Smart Scribe を区別したい場合は `detector = "soniox_log"` を選びます。監視対象はログの末尾に追加される音声入力の開始・停止の記録です。`[soniox]` の `log_path` を省略するか空にすると `%LOCALAPPDATA%\com.soniox.sonioxdesktop\logs\Soniox.log` を使います。変更する場合は絶対パスで指定します。`poll_interval_ms` は 10〜500 ミリ秒で、既定値は 15 です。

両方式とも Discord の `rpc` と `rpc.voice.read` が必要です。`mode = "rpc"` では `rpc.voice.write` も使います。書き込みを認可できない場合は `mode = "rpc_read_keybind"` を選び、Discord の「ミュート切り替え」に `[keybind]` の `toggle_mute` と同じキー（F1〜F24、既定は F24）を割り当てます。他の操作と重なるキーは避けてください。

設定は録音、ミュートの操作、認証処理が終わってから切り替わります。「ミュート復元未確認」と表示されたら Discord の状態を確認してください。常駐版を終了してから `Start-Process $exe -ArgumentList '--probe-rpc' -NoNewWindow -Wait` を実行すると、通話中に `mute` と `release` で動作を確認できます。`quit` で終了します。

## プライバシーとアンインストール

WASAPI から音声サンプルを取得しません。Soniox のログから発話本文を保存したり送信したりすることもありません。診断用の `app.log` と認証処理の状態は `%LOCALAPPDATA%\dictation-discord-mute\` に保存します。更新トークンは Windows 資格情報マネージャーに保存します。

1. トレイで「Windows 起動時に自動起動」のチェックを外し、「終了」を選びます。
2. 「資格情報マネージャー」の「Windows 資格情報」から、使用した ID ごとに `dictation-discord-mute:discord-rpc-refresh-token:v1:<client_id>` を削除します。
3. `%LOCALAPPDATA%\Programs\dictation-discord-mute\`、`%APPDATA%\dictation-discord-mute\`、`%LOCALAPPDATA%\dictation-discord-mute\` を削除します。
