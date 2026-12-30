# Dictation Discord Mute

[English](README.en.md) · [MIT ライセンス](LICENSE)

Windows 10 / 11 で音声入力を始めると、Discord デスクトップ版で通話中の自分のマイクをミュートします。入力が終わると、このアプリが同じ通話でミュートしたと確認できた場合だけ解除します。先に手動でミュートしていれば、そのままです。入力中に手動で解除すると、次の入力まで自動でミュートしません。

**話し始めの音声が一瞬、通話相手に届くことがあります。** 聞かれたくない内容を話すときは先に手動でミュートしてください。

## ダウンロードと起動

1. [Windows x64 版の ZIP をダウンロード](https://github.com/paisu-supai/dictation-discord-mute/releases/latest/download/dictation-discord-mute.zip)します。
2. ZIP を右クリックして「すべて展開」を選び、今後も使う場所にフォルダーを置きます。ZIP の中や一時フォルダー（Temp）から直接起動しないでください。
3. Discord デスクトップ版を起動してから、展開したフォルダーの `dictation-discord-mute.exe` を開きます。初回は設定画面が開きます。

実行ファイルには電子署名がないため、Windows SmartScreen が警告を出すことがあります。起動する前に配布元が [paisu-supai/dictation-discord-mute](https://github.com/paisu-supai/dictation-discord-mute/releases/latest) であることを確認し、同じリリースの `SHA256SUMS.txt` を開いてください。ZIP を保存したフォルダーで PowerShell を開き、次のコマンドで表示される `Hash` とファイル内の値を比べます。一致しない場合は起動しないでください。

```powershell
Get-FileHash .\dictation-discord-mute.zip -Algorithm SHA256
```

## 初回設定の3ステップ

1. **音声入力アプリを選びます。** 「WASAPI（汎用・推奨）」で「マイク検出を開始」を押し、音声入力を一度開始して停止します。「確認済み（開始・停止）」の行を選んで「選択を追加」を押します。すでに「監視するアプリ」にあれば追加は不要です。使わないアプリは一覧で選んで「削除」を押します。
2. **Discord に自分用のアプリを登録します。** 設定画面から [Discord 開発者ポータル](https://discord.com/developers/applications) を開き、アプリを作成します。OAuth2 で Public Client をオンにし、Redirect URI に `https://127.0.0.1` を登録して保存します。設定画面のコピーボタンを使えます。
3. **Discord に接続します。** ポータルの Application ID を設定画面に貼り付け、「保存して接続」を押します。Client Secret は入力しないでください。Discord で認可し、設定画面の上部が「待機中」になるのを確認します。

ほかの人がいないボイスチャンネルに入り、音声入力を始めてから停止してください。Discord のマイク表示でミュートと解除の両方を確認します。「ミュート復元未確認」と出た場合も Discord で状態を確認してください。

設定画面を閉じてもアプリは常駐します。もう一度開くにはタスクトレイのアイコンをダブルクリックするか、右クリックして「設定...」を選んでください。

録音中やミュートの解除中、認可待ちの間は設定の反映を保留します。設定を読み込めない場合やマイクの検出を開始できない場合は画面上部の案内を確認してください。設定ファイルは「保存して接続」を押すと書き換わります。

## 検出とミュートの設定

- WASAPI は有効な録音デバイスをすべて監視します。起動時にすでにマイクを使っていたアプリは一度停止してから試してください。マイクを開いたままにするアプリでは入力の区切りを判別できません。ブラウザーや `svchost.exe` を選ぶと、別のタブやサービスがマイクを使ったときにも反応します。
- Soniox の音声入力と Smart Scribe を区別したい場合は「Soniox ログ監視」を選びます。ログの末尾に追加される音声入力の開始と停止の記録を読み取ります。
- 通常は「RPC 直接制御（推奨）」で Discord のミュートを操作します。書き込みを認可できない場合は「RPC 読み取り＋キーバインド」（`rpc_read_keybind`）を選び、Discord の「ミュート切り替え」にも同じキーを設定してください。ほかのアプリに誤入力するおそれがあるため、ほかの操作に割り当てていない F13〜F24 を推奨します。

## 保存先とアンインストール

このアプリは WASAPI から音声サンプルを取得しません。Soniox のログから発話本文を保存したり送信したりすることもありません。

1. 自動起動を有効にした場合は設定画面で「Windows 起動時に自動起動」のチェックを外し、「保存して接続」を押します。
2. タスクトレイのメニューで「終了」を選び、展開したフォルダーを削除します。
3. 設定も消す場合は `%APPDATA%\dictation-discord-mute\config.toml` を削除します。診断用の `app.log` と認証処理の状態は `%LOCALAPPDATA%\dictation-discord-mute\` にあります。不要ならこのフォルダーも削除します。
4. 更新トークンを消すには Windows 資格情報マネージャーの「Windows 資格情報」で、使用した ID ごとに `dictation-discord-mute:discord-rpc-refresh-token:v1:<client_id>` を削除します。

## 開発者向け

### ソースからのビルドと動作確認

Rust の MSVC ツールチェーンと Visual Studio の C++ ビルドツールを用意し、リポジトリのルートで PowerShell を開きます。配布用 ZIP とチェックサムは `.\scripts\package.ps1` で作成できます。

```powershell
cargo build --release -j 2 --locked
$exe = ".\target\release\dictation-discord-mute.exe"
Start-Process $exe -ArgumentList '--probe-wasapi' -NoNewWindow -Wait
```

音声入力を試し、`Active` から `Inactive` または `Expired` に変わるプロセスを確認します。`(multi-process)` と表示される共有セッションは対象外です。`-ArgumentList '--probe-wasapi','--json'` で通知ごとに JSON を1行表示します。常駐中も実行でき、設定や資格情報を読みません。Ctrl+C で終了します。

Discord との通信を調べるには常駐版を終了し、`Start-Process $exe -ArgumentList '--probe-rpc' -NoNewWindow -Wait` を実行します。無人の通話で `mute` と `release` を試し、`quit` で終了してください。[未審査アプリのローカル RPC](https://docs.discord.com/developers/topics/rpc#restrictions) を使えるのは所有者本人と最大50人のテスターです。

元のアプリが Soniox のログを監視したときの実測値は 21.3 ms です。WASAPI で検知してから Discord に反映されるまでの時間は未測定です。

ビルドしたアプリをローカルにインストールする場合は先にトレイの「終了」を選び、`.\scripts\install-local.ps1` を実行してください。スクリプトはコピー前後のハッシュを照合し、仮の実行ファイルに `--check-integrity` を渡して整合性レベルが Medium 以上か確認します。両方の確認が済むと `%LOCALAPPDATA%\Programs\dictation-discord-mute\` の実行ファイルを置き換えます。

### config.toml の手動編集

トレイの「設定ファイルを開く」で編集し、保存後に「設定を再読み込み」を選びます。`client_id` に数字の Application ID を引用符で囲んで入れます。空欄の間は接続しません。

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

`watch_processes` には実行ファイル名を1〜64件指定します。英字の大小は区別せず、`.exe` は省略できます。`Wispr Flow.exe` のように名前の途中に半角スペースを使えますが、前後の空白や半角スペース以外の空白、制御文字、パス、Discord 本体の名前は指定できません。複数の対象がマイクを使うと、すべて停止してから `unmute_delay_ms`（0〜5000 ミリ秒）後に解除します。

`detector = "soniox_log"` で `log_path` を省略するか空にすると、`%LOCALAPPDATA%\com.soniox.sonioxdesktop\logs\Soniox.log` を使います。変更する場合は絶対パスを指定します。`poll_interval_ms` は10〜500 ミリ秒で、既定値は15です。

両方式とも Discord の `rpc` と `rpc.voice.read` が必要です。`mode = "rpc"` では `rpc.voice.write` も使います。`mode = "rpc_read_keybind"` では `toggle_mute` に F1〜F24 を指定します。既定は F24 です。
