<div align="center">

[English](README.md) | [한국어](README.ko.md) | [日本語](README.ja.md)

  <img src="public/icon.png" alt="KeyGlow アイコン" width="112" />

# KeyGlow

### キーボードを見て、すべてのキーをコントロール。

Windows 向けの軽量・ローカルファーストなビジュアルキーボードコントローラーです。

画面上のキーボードで任意のキーをクリックすると無効化でき、もう一度クリックすればすぐに有効化できます。KeyGlow は UI 上の表示だけでなく、Windows の入力レイヤーで実際のキー入力を制御します。

[![Windows 10/11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?logo=windows11&logoColor=white)](#対応プラットフォーム)
[![Tauri 2](https://img.shields.io/badge/Tauri-2-24C8DB?logo=tauri&logoColor=white)](https://tauri.app/)
[![Rust](https://img.shields.io/badge/Rust-native%20input-000000?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![React](https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=111)](https://react.dev/)
[![Local First](https://img.shields.io/badge/privacy-local--first-B6F25C)](#プライバシー)

[ウェブサイト](https://keyglow.trenchclub.dev/) · [X @0xSAPGUN](https://x.com/0xSAPGUN) · [GitHub](https://github.com/sapgun/KeyGlow)

> **ステータス:** v0.1.0、プレリリースです。公開リリースはまだ発行されていないため、ソースからビルドするか CI アーティファクトを使ってください。実機での物理キー検証は進行中です。

</div>

---

## なぜ KeyGlow？

多くのキーボード設定ソフトは特定メーカーのハードウェアに依存しています。KeyGlow は Logitech、Razer、Keychron、Leopold、Akko など特定ブランドに縛られない汎用ビジュアルコントローラーを目指しています。

使用中の実キーボードに最も近いキーボードタイプを選び、画面上で各キーを直接コントロールできます。

- キーをクリック → 無効化
- もう一度クリック → 有効化
- 実際のキー入力 → UI 上でリアルタイム点灯
- 再起動なしでキーボードタイプを切り替え
- 作業用 / ゲーム用 / カスタムプロファイルを保存
- アカウント、テレメトリ、クラウド不要でローカル動作

> KeyGlow はキーボードの見た目だけを再現するモックではありません。無効化されたキーは Windows の低レベルキーボードフックで実際にブロックされます。

## インターフェース

KeyGlow の状態表現はシンプルです。

| 状態 | 意味 |
| --- | --- |
| 🟢 発光 | 有効なキー |
| ✨ 強く発光 / 押下 | 現在実際に押されているキー |
| ⚫ 暗い | 無効なキー |

### スクリーンショット

<p align="center">
  <img src="docs/assets/keyglow-gui-2026-12-30.jpg" alt="固定キーボードステージ、上部ステータスバー、設定ドロワーが開いた KeyGlow メイン画面" width="100%" />
</p>

## 主な機能

### キーごとのビジュアル制御

固定されたキーボードステージでキーをクリックすると、現在のプロファイルでの動作がインスペクターに表示され、オン/オフ、リマップ、マクロ設定をすぐ行えます。ステータスバーには有効なプロファイルが選ばれた理由（手動固定、アプリルール一致、デフォルト）が常に表示されます。初回起動時は目的カード（誤入力キーの無効化、定番リマップ、猫ロック、QMK/VIA 読み込み）と信頼バナーが表示され、シンプル/リスト表示の切り替えで全ルールパネルにすぐ届き、レイアウト・デバイス・緊急ショートカットは設定ドロワーにあります。

**Ctrl+K** で変更を依頼できます。プリセットを選ぶか作成するとシミュレーション Diff が表示され（変わるキーはステージで黄色く光ります）、確認して適用またはキャンセルします。適用した変更は元に戻せます。エージェント CLI と同じ検証済み plan サービスを使い、緊急解除の変更依頼は物理キー専用ポリシーで拒否されます。

### リアルタイムキーグロー

実キーボードの key-down / key-up イベントを UI に反映し、仮想キーボードをリアルタイムのコントロールサーフェスとして表示します。

### 複数のキーボードタイプ

KeyGlow は物理キーボードのタイプと動作プロファイルを別々に管理します。

| キーボードタイプ | 説明 |
| --- | --- |
| デスクトップキーボード | テンキー付きの一般的な PC キーボード |
| スリムデスクトップ | テンキーのない一般的なデスクトップキーボード |
| コンパクトキーボード | 矢印キーとファンクションキー列を備えた小型配列 |
| ミニキーボード | 矢印キーあり、独立したファンクションキー列なし |
| ノートPC風キーボード | 独立した矢印キーとファンクションキー列を省いた最小配列 |
| フルサイズ ISO キーボード | 105 キー。Left Shift 横の追加キーと tall Enter を含む |
| フルサイズ JIS キーボード | 109 キー。変換・無変換・かなキーを含む |
| HHKBスタイルキーボード | 60 キー。Caps 位置に Control、Enter 上に Delete |
| Aliceスタイルキーボード | 66 キー。B キー2個とスペースバー2個の分割エルゴノミクス配列 |
| スプリットキーボード | 76 キー。サムクラスター付きの左右分離型 |

ユーザー向け UI では TKL、75%、65%、60% といった愛好家向けの比率表記よりも、形を直感的に理解しやすいキーボードタイプ名を使用します。

内部では `fullsize-ansi`、`tkl-ansi`、`75-ansi`、`65-ansi`、`60-ansi` といったデータ駆動のレイアウト定義を維持しているため、レンダラーを作り直さずに新しいキーボードタイプを追加できます。HHKB、Alice、スプリットレイアウトはレイアウトパック（`hhkb`、`alice`、`split`）として提供され、`registerLayoutPack` で登録されます。

カスタムレイアウトは検証済み JSON ファイル（最大 64 KiB、120 キー）からインポートし、適用前にプレビューできます。インポートしたレイアウトは一覧で「読み込み」と表示されます。

### プロファイル

用途ごとに異なるキー状態を保存できます。

- Default
- Gaming
- Coding
- カスタムプロファイル

プロファイルの作成、複製、名称変更、リセット、削除、再起動後の復元に対応します。

### アプリごとのプロファイル

フォアグラウンドアプリが変わると、プロファイルが自動で切り替わります。アプリの実行ファイルをプロファイルに結び付けるルールを追加すると、フォアグラウンドを 50 ms ごとに確認し、200 ms のデバウンス後に切り替えます。ルールはウィンドウタイトルではなく実行ファイルのパスで照合します。

優先順位: Cat Lock > 緊急解除後の休止 > 手動選択 > アプリルール > Default。手動選択はフォアグラウンドが変わっても維持され、自動切り替えに戻るには「自動切り替えを再開」を使います。切り替え時に `settings.json` は書き込まれません。保存されるプロファイルは手で選んだもののままです。

### キーリマップ

プロファイルごとに 1 つのキーを別のキーに置き換えます。置き換えたキーはユーザーモードで `SendInput` により注入されます。ドライバー、管理者権限、レジストリ変更は不要です。注入されたキーは再びリマップされないためループは起きず、注入に失敗した場合は元の物理キーがそのまま渡されます。緊急ショートカットと Cat Lock はリマップより常に優先されます。

### マクロとレイヤー

マクロはキー down/up ステップと各ステップ前の待ち時間で構成します。プロファイルあたり最大 16 個、マクロあたり最大 64 ステップ、ステップあたり 5000 ms、1 回の実行 30000 ms まで可能です。実行中にトリガーを再び押しても無視され、他のキーは動作し続けます。Esc（または指定したキャンセルキー）を押すと実行は即座に停止し、押されていたステップキーが解放されます。

レイヤーは有効な間、基本キーマップを置き換えます。切り替えキーはホールドモード（押している間だけ有効）またはトグルモード（押すたびに切り替え）で動作し、切り替えキー自体は消費されます。

### QMK / VIA のインポートとエクスポート

QMK `keymap.json` や VIA JSON ファイルをプロファイルにインポートできます（基本キーマップとレイヤー。マクロはインポートしません）。プロファイルをエクスポートすることもできます。キーボードへのファームウェア書き込みは対象外です。KeyGlow は Windows でキーを制御するアプリであり、ファームウェアツールではありません。

### 🐈 Cat Lock

猫、子ども、清掃用クロスなどがキーボードに乗ったとき、すべてのキーを即座にブロックできる機能です。

Cat ボタン、または緊急ショートカット（設定可能。既定値は `Ctrl + Shift + F12`）で解除できます。

<p align="center">
  <img src="docs/assets/keyglow-cat-lock.jpg" alt="光るキーボードの上に座る猫 — Cat Lock がその足から入力を守ります" width="100%" />
</p>

### 緊急解除

`Ctrl + Shift + F12` は通常のプロファイルでは無効化できません。実行するとすべてのキーを即座に有効化し、Default プロファイルに戻ります。

ショートカットは設定で変更できます。Ctrl / Shift / Alt のうち 2 つ以上とメインキーを選択してください（例: F12 が動作しないキーボードでは `Ctrl + Shift + U`）。`Ctrl + Shift + F12` は常にフォールバックとして残ります。

### システムトレイ

メインウィンドウを閉じると KeyGlow はトレイに隠れます。トレイメニューから完全終了するとキーボードフックが解除され、通常の入力状態に戻ります。

### 多言語 UI

現在の対応言語:

- English
- 한국어
- 日本語

### 接続中のキーボード（観測専用）

設定ドロワーに接続中のキーボード一覧（インターフェースパス、VID/PID、Windows が提供する場合はフレンドリー名）が表示され、入力がどのキーボードからのものか示され、ホットプラグ時に更新されます。観測専用です。ドライバーなしのデバイス別ブロックは不可能なため約束しません。フックが飲み込んだキーは `WM_INPUT` が届かないことがあり、フィルタリング中は観測が途切れる場合があります。システム/ファントム項目はキーボード数から除外して折りたたんで表示します。

### エージェント CLI

`keyglow-cli.exe` を使うと、AI エージェントやスクリプトが GUI を
操作せずに KeyGlow の状態を読み、検証済みの変更を適用できます。
`status`、`devices`、`doctor`、`watch`（NDJSON 状態メタ
イベント）、`schema`、`capabilities` の読み取りに加え、plan
ベースの書き込み（`plan preview` のドライラン diff、revision
競合チェックと冪等性キー付き `plan apply`、change id による
`undo`）、`profile activate`（pinned/auto）、`profile
resume-auto`、`cat-lock enable`（任意の TTL）を提供します。
すべての書き込みは変更レシートを返します。実行中のアプリとは
ローカル named pipe で通信します（所有者のみの DACL、ネットワーク
なし）。設計上、緊急解除、Cat Lock 解除、安全 epoch リセット、
キー注入のコマンドはなく、plan で緊急解除キーを無効化や
リマップすることもできず、キー入力データも公開されません。
実機でのパイプ動作はまだ検証中です（Test 27–28）。詳細:
[docs/AGENT-NATIVE.md](docs/AGENT-NATIVE.md)。
エージェント向けスキルパッケージは
[skills/keyglow](skills/keyglow/SKILL.md)、公開 JSON スキーマは
[docs/schema](docs/schema/protocol.schema.json) にあります。

```text
keyglow-cli status --json
keyglow-cli doctor
keyglow-cli plan preview --file plan.json --json
keyglow-cli plan apply --plan-id ID --expected-revision N --json
keyglow-cli undo --change-id ID
keyglow-cli profile activate gaming --pinned
keyglow-cli cat-lock enable --ttl 600
```

まず preview で diff を確認し、preview の revision で apply
します。`conflict` が出たら状態が動いたということなので、強制
せず再 preview してください。終了コード: 0 成功、2 検証/競合、
3 境界拒否、4 アプリ未起動。

## 仕組み

```text
物理キーボード
     ↓
WH_KEYBOARD_LL  (SetWindowsHookExW)
     ↓
KeyGlow FilterEngine
     ↓
 無効化されている？
    /       \
   はい      いいえ
   ↓          ↓
イベント遮断   CallNextHookEx
               ↓
          Windows アプリ
```

キーボードフックのコールバックは意図的に最小限に保っています。

- ディスク I/O なし
- ネットワーク要求なし
- 入力キーの永続ログなし
- フック内部で React 処理なし
- 低コストなインメモリ状態確認とイベント転送のみ

UI 更新は非同期で配信し、キーボードフィルタリングの遅延を抑えます。

## 対応プラットフォーム

| プラットフォーム | 状態 |
| --- | --- |
| Windows 11 | ✅ 対応 |
| Windows 10 | ✅ 対応 |
| macOS | ⏳ 未対応 |
| Linux | ⏳ 未対応 |

Windows 固有の入力コードはネイティブのプラットフォーム層に分離されており、将来の他 OS 対応を拡張しやすい構成です。

## クイックスタート

### 必要環境

- Node.js 20+
- Rust stable 1.77+
- WebView2
- MSVC C++ toolchain を含む Visual Studio Build Tools

### 開発実行

```bash
git clone https://github.com/sapgun/KeyGlow.git
cd KeyGlow
npm install
npm run tauri dev
```

レイアウト生成スクリプト変更後の JSON 再生成:

```bash
npm run gen:layouts
```

全テスト実行:

```bash
npm run test:all
```

## Windows ビルド

```bash
npm run tauri build
```

想定出力:

```text
src-tauri/target/release/bundle/nsis/KeyGlow_0.1.0_x64-setup.exe
release/KeyGlow_0.1.0_x64-setup.exe

src-tauri/target/release/keyglow.exe
release/KeyGlow.exe
```

現在のインストーラーはユーザー単位インストールを使用し、通常利用では管理者権限を必要としません。

## プライバシー

KeyGlow はローカルファーストで設計されています。

- テレメトリなし
- アナリティクスなし
- クラウドアカウントなし
- ネットワーク接続不要
- 入力したキー履歴をディスクに保存しない
- レジストリによる永続的なキー無効化なし

リアルタイム key-down/up イベントは、ローカル UI でキーキャップを光らせる目的にのみ使用されます。

設定は通常、次の場所に保存されます。

```text
%APPDATA%\com.keyglow.app\settings.json
```

## 安全性と制限事項

KeyGlow は通常のユーザーモード内で動作するよう設計されています。

- 現在のフィルタリングは個々の物理キーボードではなく Windows セッション全体に適用されます。
- キーリマップ、マクロ、レイヤーは `SendInput` でキーを注入します（ユーザーモード、ドライバー不要）。注入されたキーは管理者権限のアプリに届かない場合があり（UIPI）、再びリマップされたり緊急ショートカットのカウントに含まれたりしません。
- `Ctrl + Alt + Delete` と Secure Attention Sequence は Windows によって保護されています。
- 多くのキーボードでは `Fn` はファームウェア側で処理されるため、通常の Windows キーとしてフックできません。
- KeyGlow が終了またはクラッシュした場合、フックも消えるため通常のキーボード入力に戻ります。

詳細: [docs/LIMITATIONS.md](docs/LIMITATIONS.md)

## プロジェクトドキュメント

- [Architecture](docs/ARCHITECTURE.md)
- [Known limitations](docs/LIMITATIONS.md)
- [Manual test checklist](docs/TEST-CHECKLIST.md)
- [Agent-native surface](docs/AGENT-NATIVE.md)
- [Agent skill package](skills/keyglow/SKILL.md)
- [JSON Schemas](docs/schema/protocol.schema.json)
- [QMK / VIA](docs/QMK-VIA.md)
- [Emergency shortcut](docs/EMERGENCY-SHORTCUT.md)
- [Device research](docs/DEVICE-RESEARCH.md)
- [Remapping ADR](docs/ADR-REMAPPING.md)

## ロードマップ

今後残っている項目:

- **ASMR テーマサウンド**（進行中、まだマージ前）: 手続き的に合成
  するキー音と質感テーマ — River Pebble（小石）と Snap Brick
  （ブリック）— 既定でオフ、物理 key-down のみ発音、入力内容を
  漏らすキー固定ピッチは使いません。ビジュアルスキン、テーマ
  メーカー、プロファイル連動テーマはオーディオコアの次です。
- **MCP アダプター**: 同じ検証済み plan サービスの上に薄い
  `keyglow-cli mcp` stdio 層を載せ、MCP クライアントにも同じ
  preview/apply/undo フローと同じ安全境界を使わせます。
- **キー別 RGB / リアクティブライティング / OpenRGB**: 未実装
  です。現在の KeyGlow はキーボードの照明ではなくキー動作を
  制御します。
- **macOS / Linux**: まだありません。入力レイヤーは Windows
  専用です。

<p align="center">
  <img src="docs/assets/keyglow-theme-teaser.jpg" alt="テーマティーザー: 左半分は小石キーキャップ、右半分はブリックキーキャップ、ライムのグロー — your keyboard, your vibe" width="100%" />
</p>

## コントリビューション

Issue、バグ報告、キーボードタイプ/レイアウトの追加、UX フィードバック、Pull Request を歓迎します。

キーボードフック関連のバグを報告する際は、次の情報を含めてください。

- Windows バージョン
- キーボードタイプ / プロファイル
- 問題のあるキー
- 緊急解除後も再現するか

## ❤️ KeyGlow をサポート

KeyGlow が役に立った場合は、Star、再現可能なバグ報告、キーボードレイアウトの貢献、プロジェクト共有、または寄付で開発を支援できます。

[![Ko-fi](https://img.shields.io/badge/Ko--fi-Support%20KeyGlow-FF5E5B?logo=kofi&logoColor=white)](https://ko-fi.com/sapgun)

### Crypto

| ネットワーク / 方法 | 寄付先 |
| --- | --- |
| Ethereum | `0xDF2930264Cf2285eB76C232b3a1233f0c5D4b471` |
| Solana | `BzsE914REG8op1uonEv7rz2NxiS9k3Jcrivz84NdNd5H` |
| Tether ID | `sapgun98@tether.me` |

> 送金前に宛先とネットワークを必ず再確認してください。暗号資産の送金は取り消せません。Ethereum アドレスには Ethereum ネットワーク、Solana アドレスには Solana ネットワークを使用してください。Tether ID は `tether.me` 識別子を明示的にサポートするサービスからのみ利用してください。

PayPal は公開 PayPal 決済リンクまたは PayPal.Me URL が用意でき次第追加予定です。PayPal アカウントのダッシュボード URL は公開寄付リンクではありません。

---

<div align="center">

Built with Tauri · Rust · React · TypeScript

**KeyGlow — キーボードを見て、すべてのキーをコントロール。**

[ウェブサイト](https://keyglow.trenchclub.dev/) · [X @0xSAPGUN](https://x.com/0xSAPGUN) · [Update post (EN)](https://x.com/0xSAPGUN/status/2138063232548094081) · [업데이트 글 (KO)](https://x.com/0xSAPGUN/status/2138130884826148986)

</div>
