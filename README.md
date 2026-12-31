# HushCord

[English](README.en.md) · [MIT ライセンス](LICENSE) · [画像付きの手順を GitHub で見る](https://github.com/paisu-supai/hushcord)

Windows 10 / 11 で音声入力を始めると、Discord デスクトップ版で通話中の自分のマイクをミュートします。入力が終わると、このアプリが同じ通話でミュートしたと確認できた場合だけ解除します。先に手動でミュートしていれば、そのままです。入力中に手動で解除すると、次の入力まで自動でミュートしません。

HushCord は Discord 公式とは無関係の独立したオープンソースツールです。

**話し始めの音声が一瞬、通話相手に届くことがあります。** 聞かれたくない内容を話すときは先に手動でミュートしてください。

## ダウンロードから接続までの3ステップ

旧版をお使いの場合は、起動前に[旧版からの移行](#旧版からの移行)をご覧ください。

1. [Windows x64 版の ZIP](https://github.com/paisu-supai/hushcord/releases/latest/download/hushcord-windows-x64.zip) をダウンロードし、[配布元とハッシュを確認](#windows-の警告smartscreenと安全な確認手順)します。
2. ZIP を右クリックして「すべて展開」を選び、今後も使うフォルダーに展開します。Discord デスクトップ版を起動してから、展開先の `hushcord.exe` を開きます。
3. 初めて使うときは設定画面が自動で開きます。左の[ステップ 1](#1-音声入力アプリを選ぶ) で音声入力アプリを選び、右の[ステップ 2](#2-discord-に自分用のアプリを登録する) で Client ID を入力して「保存して接続」を押します。

![初回設定画面](docs/setup-overview.png)

## Windows の警告（SmartScreen）と安全な確認手順

実行ファイルに電子署名がないため、初回起動時に Windows Defender SmartScreen が「Windows によって PC が保護されました」と表示することがあります。警告の有無にかかわらず、起動前に次の手順で ZIP を確認してください。

1. [GitHub の配布ページ](https://github.com/paisu-supai/hushcord/releases/latest)で配布元が `paisu-supai/hushcord` であることを確認します。ZIP と同じリリースの「Assets」から [SHA256SUMS.txt](https://github.com/paisu-supai/hushcord/releases/latest/download/SHA256SUMS.txt) をダウンロードします。
2. エクスプローラーで ZIP の保存先を開き、アドレスバーに `powershell` と入力して Enter キーを押します。開いた PowerShell で次のコマンドを実行します。

   ```powershell
   Get-FileHash .\hushcord-windows-x64.zip -Algorithm SHA256 | Format-List Hash
   ```

3. メモ帳で `SHA256SUMS.txt` を開き、`hushcord-windows-x64.zip` の左にある文字列と PowerShell の `Hash` が最後まで一致するか確認します。**配布元やハッシュの一致を確認できない場合は起動しないでください。**

ZIP の中や一時フォルダー（Temp）から直接起動しないでください。SmartScreen の警告が出たら、配布元を確認し、ハッシュが一致した場合だけ「詳細情報」→「実行」を選んでください。Windows の保護機能は無効にしないでください。

Windows 11 で Smart App Control（スマート アプリ コントロール）が「オン」の場合は、未署名の実行ファイルがブロックされることがあります。その場合は[ソースからビルド](#ソースからのビルドと動作確認)する必要があります。ビルドしたファイルも Windows の設定によっては実行できません。

## 旧版からの移行

`dictation-discord-mute` v0.1〜v0.2 から更新する場合は、旧版を終了してから HushCord を起動してください。設定ファイルを手で編集する必要はありません。

HushCord の初回起動時に `%APPDATA%\hushcord\config.toml` がなければ、旧版の `%APPDATA%\dictation-discord-mute\config.toml` と Client ID ごとの認証状態（`auth-state.json`）を自動でコピーします。旧版のファイルはそのまま残し、移行先にある認証状態も上書きしません。

旧版で `detector = "soniox_log"` を使っていた場合は、設定を読み込むと自動で `soniox.exe` を監視します。以前のログ設定は無視し、設定画面で保存すると HushCord の設定ファイルを新しい形式に書き換えます。

Windows 資格情報に HushCord のリフレッシュトークンがまだない場合は、旧版の `dictation-discord-mute:discord-rpc-refresh-token:v1:<client_id>` を読み取り専用で参照します。次にトークンを保存または更新するときは `hushcord:discord-rpc-refresh-token:v1:<client_id>` に書き込みます。

旧版で自動起動を有効にしていた場合は、HushCord の設定画面で「Windows 起動時に自動起動」にチェックを入れ、「保存して接続」を押してください。二重起動を防ぐため、先に `HushCord` を登録してから旧版の登録 `DictationDiscordMute` を削除します。

## 初回設定と動作確認

### 1. 音声入力アプリを選ぶ

1. 設定画面の左側で「マイク検出を開始」を押します。
2. いつも使うアプリで音声入力を1回オンにしてからオフにします。
3. 「確認済み（開始・停止）」と表示された行を選び、「選択を追加」を押します。すでに「監視するアプリ」にあれば追加は不要です。使わないアプリは一覧で選んで「削除」を押します。

### 2. Discord に自分用のアプリを登録する

設定画面の右側にある「ステップ 2. Discord とつなぐ」に必要なのは、自分用のアプリの Client ID です。Discord デスクトップ版を操作する[ローカル RPC](https://docs.discord.com/developers/topics/rpc#restrictions) を未審査のアプリで使えるのは所有者本人と最大50人のテスターに限られるため、利用者ごとに自分用のアプリを作ります。

![Discord 開発者ポータルでのアプリ登録手順](docs/discord-portal-guide.png)

1. 設定画面で「Discord 開発者ポータルを開く」を押し、[ポータル](https://discord.com/developers/applications)に自分の Discord アカウントでログインします。
2. 右上の「新しいアプリケーション」（New Application）を押し、`my-hushcord` など好きな名前を入力して「作成」（Create）を押します。名前に `Discord` を含めると作成時にエラーになります。
3. 左メニューの「OAuth2」を開き、「公開クライアント」（Public Client）をオンにして「変更を保存」（Save Changes）を押します。
4. 「リダイレクト」（Redirects）で「他を追加」（Add Redirect）を押します。設定画面の「https://127.0.0.1 をコピー」を押し、ポータルの入力欄に `https://127.0.0.1` を貼り付けて「変更を保存」（Save Changes）を押します。
5. 「OAuth2」画面上部の「クライアント情報」（Client Information）から「クライアントID」（Client ID）をコピーし、設定画面の「Client ID（Application ID）」欄に貼り付けます。「一般情報」（General Information）の「Application ID」と同じ数字です。

**「クライアントシークレット」（Client Secret）には触れず、設定画面にも入力しないでください。** 「秘密をリセット」（Reset Secret）も押さないでください。

### 3. Discord に接続して動作を確認する

1. 設定画面で「保存して接続」を押します。初回は Discord デスクトップ版で音声設定の読み取りと変更の許可を求められるので「認証（Authorize）」を押します。
2. 設定画面の上部に「待機中」と表示されたら接続完了です。次回からは保存したリフレッシュトークンで自動接続するため、通常は毎回認証する必要はありません。
3. ほかの人がいないボイスチャンネルで音声入力を始めてから停止してください。Discord のマイク表示でミュートと解除の両方を確認します。「ミュート復元未確認」と出た場合も Discord で状態を確認してください。

設定画面を閉じてもアプリは常駐します。もう一度開くにはタスクトレイのアイコンをダブルクリックするか、右クリックして「設定...」を選んでください。

録音中やミュートの解除中、認可待ちの間は設定の反映を保留します。設定を読み込めない場合やマイクの検出を開始できない場合は画面上部の案内を確認してください。設定ファイルは「保存して接続」を押すと書き換わります。

## 検出とミュートの設定

Windows 音声入力、Soniox、Wispr Flow、AquaVoice、Claude、ChatGPT など、複数の音声入力アプリをまとめて監視できます。アプリごとに[ステップ 1](#1-音声入力アプリを選ぶ) の手順で「監視するアプリ」に追加してください。

このアプリは WASAPI で有効な録音デバイスをすべて監視し、実行ファイル名ごとにマイクの使用を検知します。同じ実行ファイルを使う場合は音声入力とほかの用途を区別できません。たとえば、Soniox の別の機能やブラウザーの別のタブでマイクを使ったときにも Discord がミュートされることがあります。`svchost.exe` を登録すると、別のサービスがマイクを使ったときにも反応します。

起動時にすでにマイクを使っていたアプリは一度停止してから試してください。マイクを開いたままにするアプリでは入力の区切りを判別できません。

設定画面の左下にある「詳細設定を表示」を押すと、キーバインド（`rpc_read_keybind`）とミュート解除までの待ち時間を変更できます。

通常は「RPC 直接制御（推奨）」で Discord のミュートを操作します。書き込みを認可できない場合は「RPC 読み取り＋キーバインド」を選び、Discord の「ミュート切り替え」にも同じキーを設定してください。ほかのアプリに誤入力するおそれがあるため、ほかの操作に割り当てていない F13〜F24 を推奨します。

## よくあるトラブルと対処

### 話し始めの一音が相手に届く

WASAPI で音声入力を検知し、RPC でマイクを操作したときの遅延を実際の Discord 通話で測りました。音声入力を始めてからマイクがミュートされるまでに 46.3 ms、入力を止めてからミュートが解除されるまでに 115.8 ms かかりました。解除までの時間には既定の待ち時間 100 ms が含まれます。

遅延は環境や Discord の負荷によって変わります。聞かれたくない内容を話すときは先に手動でミュートしてください。

WASAPI での検知にかかる時間だけを測ると、音声入力の開始は 18.7 ms、停止は 20.6 ms でした。

### 「Discord 接続待ち」のまま変わらない

1. Discord デスクトップ版が起動しているか確認します。ブラウザー版には接続できません。
2. 短時間に保存や再接続を繰り返すと、Discord 側の制限で接続に10秒以上かかることがあります。再度保存せずに少し待つと自動で再接続します。
3. 変わらなければ、`client_id` 欄に「Client ID」の数字だけが入っているか確認します。「Client Secret」は使いません。ポータルの「OAuth2」で「Public Client」がオンになっていて、「Redirects」に `https://127.0.0.1` が保存されているかも確認してください。

### マイク検出で「確認済み（開始・停止）」にならない

検出を始める前からマイクを使っていた場合は、いったん音声入力を止めてください。検出中にもう一度音声入力を開始して停止し、両方を検出できると「確認済み（開始・停止）」に変わります。

NVIDIA Broadcast や OBS、常時録音するアプリなどがマイクを開いたままにしていると、そのアプリは「現在使用中」や「停止未確認」のままになり、音声入力の区切りを検出できません。

### 「録音中・自動ミュート未確認」と表示される

通話していないときや、すでに手動でミュートしているときに音声入力を始めると、この表示になります。Discord のミュート状態は変わりません。スピーカーミュート（Deafen）中も自動でミュートしたり解除したりしません。入力中に手動でミュートを解除した場合は、次の入力まで再びミュートしません。

### フォルダーを移動した後の自動起動

自動起動を登録した後で展開先のフォルダーを移動した場合は、移動先からアプリを起動してください。設定画面に「チェックすると自動起動の登録先を現在の HushCord へ切り替えます。」と表示されます。

「Windows 起動時に自動起動」にチェックを入れて「保存して接続」を押すと、登録先が現在の場所に変わります。一時フォルダー（Temp）からは自動起動を登録しないでください。

## 保存先とアンインストール

このアプリは WASAPI から音声サンプルを取得しません。

`config.toml` が破損して読み込めないときに「保存して接続」を押すと、元のファイルを同じフォルダーに `config.toml.bak` などの名前でバックアップしてから新しい設定で置き換えます。

1. 自動起動を有効にした場合は設定画面で「Windows 起動時に自動起動」のチェックを外し、「保存して接続」を押します。
2. タスクトレイのメニューで「終了」を選び、展開したフォルダーを削除します。
3. 設定も消す場合は `%APPDATA%\hushcord\config.toml` を削除します。診断用の `app.log` と認証処理の状態は `%LOCALAPPDATA%\hushcord\` にあります。不要ならこのフォルダーも削除します。
4. リフレッシュトークンを消すには Windows 資格情報マネージャーの「Windows 資格情報」で、使用した ID ごとに `hushcord:discord-rpc-refresh-token:v1:<client_id>` を削除します。旧版の資格情報も不要なら `dictation-discord-mute:discord-rpc-refresh-token:v1:<client_id>` も削除できます。

## 開発者向け

### ソースからのビルドと動作確認

Rust の MSVC ツールチェーンと Visual Studio の C++ ビルドツールを用意し、リポジトリのルートで PowerShell を開きます。配布用 ZIP とチェックサムは `.\scripts\package.ps1` で作成できます。

```powershell
cargo build --release -j 2 --locked
```

通常の起動には `target\release\hushcord.exe` を開きます。マイクの検出だけを調べる場合は、同じ PowerShell で次のコマンドを実行します。

```powershell
$exe = ".\target\release\hushcord.exe"
Start-Process $exe -ArgumentList '--probe-wasapi' -NoNewWindow -Wait
```

音声入力を試し、`Active` から `Inactive` または `Expired` に変わるプロセスを確認します。`(multi-process)` と表示される共有セッションは対象外です。`-ArgumentList '--probe-wasapi','--json'` で通知ごとに JSON を1行表示します。常駐中も実行でき、設定や資格情報を読みません。Ctrl+C で終了します。

Discord との通信を調べるには常駐版を終了し、`Start-Process $exe -ArgumentList '--probe-rpc' -NoNewWindow -Wait` を実行します。無人の通話で `mute` と `release` を試し、`quit` で終了してください。

ビルドしたアプリをローカルにインストールする場合は先にトレイの「終了」を選び、`.\scripts\install-local.ps1` を実行してください。スクリプトはコピー前後のハッシュを照合し、仮の実行ファイルに `--check-integrity` を渡して整合性レベルが Medium 以上か確認します。両方の確認が済むと `%LOCALAPPDATA%\Programs\hushcord\` の実行ファイルを置き換えます。

### config.toml の手動編集

トレイの「設定ファイルを開く」で編集し、保存後に「設定を再読み込み」を選びます。`client_id` に数字の Application ID を引用符で囲んで入れます。空欄の間は接続しません。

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

`watch_processes` には実行ファイル名を1〜64件指定します。英字の大小は区別せず、`.exe` は省略できます。`Wispr Flow.exe` のように名前の途中に半角スペースを使えますが、前後の空白や半角スペース以外の空白、制御文字、パス、Discord 本体の名前は指定できません。複数の対象がマイクを使うと、すべて停止してから `unmute_delay_ms`（0〜5000 ミリ秒）後に解除します。

両方式とも Discord の `rpc` と `rpc.voice.read` が必要です。`mode = "rpc"` では `rpc.voice.write` も使います。`mode = "rpc_read_keybind"` では `toggle_mute` に F1〜F24 を指定します。既定は F24 です。
