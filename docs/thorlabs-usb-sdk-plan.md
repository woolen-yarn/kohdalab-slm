# Phase 4 設計書：Thorlabs EXULUS USB SDK 連携（HDx / SEx）

2026-12-09

## 1. 目的と対象範囲

Thorlabs EXULUS 現行シリーズ（`Thorlabs-EXULUS_V1.0.1_Setup` 同梱 SDK）の USB 制御機能を `kohdalab-slm` に統合し、**位相ストローク（Full Wave 2π / Half Wave π）・パネル反転（H/V Flip）・内蔵テストパターン状態**をアプリから直接読み出し・設定・検証できるようにする。

| モデル群 | `DeviceControl` | 使用 DLL（64-bit） | 依存 DLL | 制御可能項目 |
|---|---|---|---|---|
| **EXULUS-HD2 / HD2HP / HD3 / HD3HP / HD4** | `ThorlabsExulusHdUsb` | `EXULUS_HD_Control.dll` | なし（Windows 標準の HID / SETUPAPI のみ。2026-12-09 に V1.0.1 の import table で確認） | 通信確認（ACK）、Phase Stroke（Full/Half Wave）、H/V Flip、内蔵テストパターン ON/OFF、デフォルト保存 |
| **EXULUS-SE1** | `ThorlabsExulusSeUsb` | `EXULUS_SE_Control.dll` | `SiUSBXp.dll` | H/V Flip（Phase Stroke・テストパターン API なし） |
| **EXULUS-HD1 / 4K1**（旧世代） | `None` | — | — | 現行 SDK 非対象のため従来どおり手動確認 |

> **重要（ビルド簡素化）**: Santec `SLMFunc.dll` と異なり、`EXULUS_HD_Control.dll` / `EXULUS_SE_Control.dll` はどちらも**純粋な `extern "C"`（`cdecl`, 64-bit）エクスポート**である（公式 Python ラッパーも `ctypes.cdll.LoadLibrary` で直接呼び出している）。したがって **C++ ブリッジ DLL の別ビルドは不要**で、Rust の使い捨てヘルパープロセスから `LoadLibraryExW` + `GetProcAddress` で直接呼び出せる。

## 2. 公式 SDK シグネチャ（確定仕様）

`Thorlabs-EXULUS_V1.0.1_Setup/Documents/Thorlabs_EXULUS_CPP_SDK/` のヘッダおよび Python ラッパーから確認した正確な ABI。

### 2.1 HDx 系（`EXULUS_HD_Control.dll`）

C++ ヘッダ上の `unsigned char&` は Windows x64 ABI では `*mut u8` と同一。戻り値は特に断りがない限り `0` 成功、負値エラー（`-1`: timeout, `-2`: invalid buffer）。

```rust
// すべて extern "C" (cdecl)
type HdList       = unsafe extern "C" fn(serial_no: *mut c_char, length: i32) -> i32; // >=0: 台数, 文字列は "SN1,Desc1,SN2,Desc2"
type HdOpen       = unsafe extern "C" fn(serial_no: *const c_char, n_baud: i32, timeout: i32) -> i32; // n_baud=38400, timeout=5; >=0: hdl
type HdClose      = unsafe extern "C" fn(hdl: i32) -> i32;
type HdSetTimeout = unsafe extern "C" fn(hdl: i32, time: i32) -> i32;
type HdCheckComm  = unsafe extern "C" fn(hdl: i32, ack_code: *mut u8) -> i32; // 0x06=Ack, 0x09=Nack, 0xBB=SPI Busy
type HdGetU8      = unsafe extern "C" fn(hdl: i32, out: *mut u8) -> i32;
type HdSetU8      = unsafe extern "C" fn(hdl: i32, val: u8) -> i32;
type HdSaveDef    = unsafe extern "C" fn(hdl: i32) -> i32;
```

エクスポート名と値定義：
- `list`, `open`, `close`, `set_timeout`, `check_communication`, `save_default_setting`
- `get_screen_horizontal_flip` / `set_screen_horizontal_flip`：`0x00` Off, `0x01` On
- `get_screen_vertical_flip` / `set_screen_vertical_flip`：`0x00` Off, `0x01` On
- `get_phase_stroke_mode` / `set_phase_stroke_mode`：`0x00` Full Wave (2π), `0x01` Half Wave (π)
- `get_test_pattern_status` / `set_test_pattern_status`：`0x00` Off, `0x01` On

注意点：
- `open(sn, 38400, 5)` の後に `set_timeout(hdl, 5)` と `check_communication(hdl, &mut ack)` を呼び、`ack == 0x06` を確認してから読み書きする（`0xBB` SPI Busy や `0x09` Nack はエラーとして返す）。
- 公式デモ（`EXULUS_HD_Control_Demo.cpp`）ではコマンド間に待機を入れているため、Write → Readback 間に短い待機（例: 100–200 ms）を挟み、確実に反映後を読み戻す。

### 2.2 SEx 系（`EXULUS_SE_Control.dll`）

```rust
// すべて extern "C" (cdecl)
type SeGetCount   = unsafe extern "C" fn() -> i32; // >=0: 台数
type SeGetSerial  = unsafe extern "C" fn(id: i32, buffer: *mut c_char) -> i32; // 0: 成功 (1024 byte buffer)
type SeGetProduct = unsafe extern "C" fn(id: i32, buffer: *mut c_char, len: *mut u8) -> i32; // 0: 成功 (255 byte buffer)
type SeOpen       = unsafe extern "C" fn(sn: *const c_char) -> i32; // >=0: hdl
type SeClose      = unsafe extern "C" fn(hdl: i32);
type SeGetFlip    = unsafe extern "C" fn(hdl: i32, flip: *mut i32) -> i32; // 0: Off, 1: On
type SeSetFlip    = unsafe extern "C" fn(hdl: i32, flip: i32) -> i32;      // 0: Off, 1: On
```

エクスポート名：
- `GetDeviceCount`, `GetDeviceSerialNumber`, `GetDeviceProductString`, `OpenDevice`, `CloseDevice`
- `GetHorizontalFlip`, `SetHorizontalFlip`, `GetVerticalFlip`, `SetVerticalFlip`

## 3. 安全設計とプロセス分離（Santec 準拠）

1. **使い捨てヘルパープロセス（`--exulus-usb-helper`）**
   - `slm-device/src/wavelength.rs` の `wait_helper` パターンを共有・踏襲する。
   - ベンダ DLL がハングしても GUI や映像ワーカーが巻き込まれないよう、1 操作ごとにサブプロセスを起動し **15 秒タイムアウト**で強制終了・回収する。自動リトライは行わない。
   - リクエスト／レスポンスは JSON（標準入力または引数 → 標準出力）で受け渡し、終了コード非 0 や JSON 不正時は「状態未確認（Read して確認すること）」としてエラーにする。
2. **DLL 探索と安全なロード**
   - 実行ファイルと同じディレクトリを最優先で探し、見つからない場合のみ標準インストール先（`C:\Program Files\Thorlabs\EXULUS\Bin` 等）をフォールバック候補にする（存在しない場合は必要 DLL 名を明示したエラーを返す）。
   - `LoadLibraryExW` に `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS` を指定し、`EXULUS_SE_Control.dll` の隣の `SiUSBXp.dll` が確実に解決されるようにする（HD の DLL はベンダ DLL に依存しない）。
3. **書き込み後の必須リードバック検証（Fail-Closed）**
   - すべての Set 操作は、書き込み後に同じセッション内で全項目を再 Read し、要求値と一致した場合のみ `Ok(ExulusUsbState)` を返す。不一致ならエラー（未確認）を返す。
4. **内蔵テストパターン ON の検知（HDx 重要安全項目）**
   - HDx は本体内蔵のテストパターンジェネレータが ON だと **HDMI 入力が無視される**。
   - Read 結果で `test_pattern == Some(true)` だった場合は UI に警告色（AMBER/ERROR）で表示し、Set 操作時には明示的に `Off (0x00)` へ戻せるようにする。
5. **非揮発保存（`save_default_setting`）の分離**
   - フラッシュ書き換えを伴うため、通常の `Set` では呼ばず、明示的なチェックボックスまたは別ボタン（`Save as Default`）でのみ実行する。
6. **実行タイミングと GUI API 境界**
   - Santec 波長制御と同じく、**映像出力が `Disconnected` のときのみ操作可能**（接続中はロック）。
   - `--gui-api` からは変更不可（GUI-only 境界を維持）。最新の読み戻し状態は `control.status` / `control.config` の読み取り情報に含めてよい。

## 4. Rust モジュール設計

### 4.1 `slm-device/src/profile.rs`
- `DeviceControl` に以下を追加：
  - `ThorlabsExulusHdUsb`（HD2 / HD2HP / HD3 / HD3HP / HD4）
  - `ThorlabsExulusSeUsb`（SE1）
- `SlmModel` ヘルパ：`usb_exulus_kind(self) -> Option<ExulusUsbKind>`（`Hd` / `Se`）。
- `DeviceProfile` に最新読み戻し記録用フィールド（すべて `#[serde(default, skip_serializing_if = "Option::is_none")]`）：
  - `exulus_usb: Option<ExulusUsbState>`（`serial`, `phase_stroke: Option<PhaseStrokeMode>`, `flip_h: bool`, `flip_v: bool`, `test_pattern: Option<bool>`）
- `switched_to()`：Santec 波長と同様に、`control` が異なる機種へ切り替えたら `exulus_usb = None` にクリアする。

### 4.2 `slm-device/src/exulus_usb.rs`（新規）
- 型定義：
  - `ExulusUsbKind { Hd, Se }`
  - `PhaseStrokeMode { FullWave, HalfWave }`（`0x00` / `0x01`）
  - `ExulusDeviceInfo { serial: String, description: String }`
  - `ExulusUsbState { serial: String, phase_stroke: Option<PhaseStrokeMode>, flip_h: bool, flip_v: bool, test_pattern: Option<bool> }`
  - `ExulusUsbAction { List, Read { serial: String }, Write { serial: String, phase_stroke: Option<PhaseStrokeMode>, flip_h: bool, flip_v: bool, test_pattern_off: bool, save_default: bool } }`
- `parse_hd_device_list(raw: &str) -> Vec<ExulusDeviceInfo>`（カンマ区切りペアの純粋パーサ、クロスプラットフォームで単体テスト可能）。
- Windows 実装：`--exulus-usb-helper` 起動（`CREATE_NO_WINDOW`, 15 秒タイムアウト）およびヘルパー本体の `LoadLibraryExW` 呼び出し。
- 非 Windows 実装：分かりやすいエラーを返す（Demo バックエンドは全 OS で動作）。

### 4.3 `slm-device/src/worker.rs` & `demo.rs`
- `Command::ExulusUsb { backend, kind, action }` と `Event::ExulusUsb(Result<ExulusUsbResult, String>)` を追加。
- `Demo` バックエンドは `DemoControl` 内に仮想 HDx / SEx デバイス状態（初期値: `FullWave`, `flip_h=false`, `flip_v=false`, `test_pattern=false`）を持ち、`List` / `Read` / `Write` をシミュレートする。

### 4.4 `slm-desktop/src/app.rs` & `app/ui.rs` & `main.rs`
- `main.rs`：起動引数の先頭で `--exulus-usb-helper` をハンドリングし、GUI を立ち上げずに JSON を標準出力して終了する（`--wavelength-helper` と同構造）。
- `Device Settings` ウィンドウ：
  - `DeviceControl::SantecUsbWavelength` → 既存の波長 UI。
  - `DeviceControl::ThorlabsExulusHdUsb` → `Scan USB`（シリアル選択コンボ）、`Phase Stroke`（Full Wave 2π / Half Wave π）、`H-Flip` / `V-Flip`、`Test Pattern` 状態表示＋OFF 強制、`Read USB` / `Set USB`、`Save Default`（任意）。
  - `DeviceControl::ThorlabsExulusSeUsb` → `Scan USB`、`H-Flip` / `V-Flip`、`Read USB` / `Set USB`。
- セッションログ（JSONL）へ `exulus_usb_readback` イベントを記録する。

## 5. テスト計画

1. **ユニットテスト（macOS / Windows 両方）**
   - `parse_hd_device_list`（0台、1台、複数台、末尾カンマ・空白・不正入力）。
   - `DeviceProfile::switched_to` で HDx ↔ SEx ↔ Santec 切替時に `exulus_usb` と `device_wavelength_nm` が相互汚染しないこと。
   - Demo バックエンドでの HDx（Full/Half Wave, Flip, Test Pattern OFF）および SEx（Flip のみ）の `List` → `Read` → `Write` → `Read` ラウンドトリップ。
2. **GUI テスト**
   - `Device Settings` で HD2 / SE1 選択時に適切な USB 制御 UI が表示され、接続中は操作無効になること。
   - `test_pattern == true` をシミュレートしたときに警告表示されること。
3. **クロスコンパイル・Lint**
   - `cargo test --workspace`、macOS / `x86_64-pc-windows-gnu` の `clippy -D warnings`、`rustfmt`。
4. **Windows 実機検証（実装後）**
   - `EXULUS_HD_Control.dll` と `EXULUS_SE_Control.dll`（+ `SiUSBXp.dll`）を実機に接続し、Scan → Read → Set → Thorlabs 純正ソフトでの状態一致を確認する。

## 6. 実装状況（2026-12-09）

本書どおり実装した。実機・実 DLL では未検証。

- `slm-device/src/exulus_usb.rs`：型、`parse_hd_device_list`、`validate_request`（SE への Phase Stroke・テストパターン・デフォルト保存の要求は SDK 呼び出し前に拒否）、`check_readback`（全項目一致のみ成功）、Windows のヘルパー起動（`wavelength::wait_helper` を共有、15 秒）と SDK 呼び出し。DLL はアプリと同じフォルダ、次に `%ProgramFiles%\Thorlabs\EXULUS\Bin`、`%ProgramFiles%\Thorlabs\EXULUS`（`ProgramFiles(x86)` も同様）の順に探す。インストール先の実パスは未確認。
- HDx の Write の順序：テストパターン OFF → Phase Stroke → H/V Flip → 150 ms 待機 → 全項目を再読込 → 一致した場合のみ `save_default_setting`。読み戻しが一致しなければ保存しない。
- `profile.rs`：`DeviceControl::ThorlabsExulusHdUsb` / `ThorlabsExulusSeUsb`、`SlmModel::usb_exulus_kind()`、`DeviceProfile::exulus_usb`。機種切替では同じ `DeviceControl` の間だけ引き継ぐ。
- `worker.rs`：`Command::ExulusUsb { backend, request }`、`Event::ExulusUsb { request, result }`。Disconnected 以外では拒否。Demo は `DemoControl` の `exulus_hd` / `exulus_se` を使い、`ignore_next_write` で読み戻し不一致を再現できる。`DeviceWorker::spawn_with_demo` を追加した。
- GUI：Device Settings に Scan USB・USB device・Phase stroke（HD）・Panel flip・Test pattern 表示（HD）・Save as device default（HD）・Read USB / Set USB。GUI の Set は HD では常にテストパターンを OFF にする。Write 開始時に記録済みの読み戻しを消し、成功時のみ記録する。テストパターン ON は ERROR、Half Wave や Flip ON は AMBER で表示し、Connect 時にもログで警告する。
- `main.rs`：Windows で `--exulus-usb-helper <JSON>`。GUI API は変更不可（`gui_only` に `exulus_usb`）、`control.status` の `native.exulus_usb` に最新の読み戻しを含める。
- テスト：`exulus_usb::tests`（パーサ、要求検証、JSON 往復、読み戻し照合）、`worker::tests::exulus_usb_demo_round_trip_is_verified_and_only_while_disconnected`、`profile::tests::usb_readbacks_never_cross_between_device_controls`、GUI テスト `exulus_hd_usb_…` と `exulus_se_usb_offers_flip_only`。

### 6.1 レビュー後の修正（2026-12-09、`docs/reviews/2026-12-09-exulus-usb-and-release-review.md`）

- 同梱 SDK（`Thorlabs-EXULUS_V1.0.1_Setup`）のヘッダとエクスポート表で ABI を照合し、一致を確認した。HD の DLL は `uart_library_win64.dll` を import しておらず（HID / SETUPAPI / KERNEL32 / USER32 のみ）、依存 DLL の案内を SE の `SiUSBXp.dll` だけに直した。
- 公式 HD デモは各コマンドの後に 500 ms 待つため、open・通信確認・各 Set の後に 200 ms の待機を入れた。
- 本書 §2.1 の型と名前はヘッダと一致する。HD の DLL には `get/set_output_status`、`get_firmWare_version` なども公開されているが未使用。
