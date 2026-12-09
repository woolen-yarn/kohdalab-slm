# レビュー & リリース前整理レポート（Thorlabs EXULUS USB SDK 実装 + 実機抜きチェック）

2026-12-09

対象：
- `docs/thorlabs-usb-sdk-plan.md` に基づく実装（`exulus_usb.rs` / `profile.rs` / `worker.rs` / `app.rs` / `app/ui.rs` / `main.rs`）
- 実機テスト抜きでのリリース前リポジトリ整理

全体として、使い捨てヘルパープロセス（15秒タイムアウト・自動リトライなし）・書き込み後リードバック照合・`Disconnected` 時のみ許可・GUI API からの変更禁止といった安全設計は計画どおり非常にきれいに実装されている。以下、実機投入前に直しておきたい 4 点（P1×1、P2×3）とリリース前整理項目をまとめる。

---

## 1. Thorlabs USB SDK 実装レビュー

### P1（修正推奨：UI ドラフトと USB 読み戻しの状態不整合）

#### 1-1. `Device Settings` でモデル変更ドラフト中に USB 操作すると読み戻しが消失・異機種へ一時混入する
- **箇所**: `crates/slm-desktop/src/app/ui.rs` (`device_settings_window`, 789–839行目) / `crates/slm-desktop/src/app.rs` (`request_exulus`, `exulus_result`)
- **現象**:
  1. 現在の確定モデルが `SantecSlm200`（`actual`）の状態で `Device Settings` を開き、モデル欄を `ThorlabsExulusHd2` に変更する（まだ `Use Settings` は押さない）。
  2. この状態で `Scan USB` / `Read USB` / `Set USB` を押すと、描画中は `self.config.profile` が一時的に `draft`（`Hd2`）に差し替わっているため、HD USB コマンドが発行される。
  3. 応答の `Event::ExulusUsb` は次フレームの `process_events()` で `self.config.profile` が `actual`（`SantecSlm200`）のときに処理され、`actual.exulus_usb` に書き込まれる。
  4. 直後の `device_settings_window()` で `draft.model.spec().control != actual.model.spec().control` のため `draft.exulus_usb` には引き継がれず、834行目の `self.config.profile.exulus_usb = draft.exulus_usb.clone();` で**せっかく読み戻した `exulus_usb` が即座に消去される**。
  5. 同じ構造は `SantecSlm200` の波長 USB 操作にも潜在する（EXULUS → Santec へドラフト切替直後に `Read/Set Wavelength` を押した場合）。
- **修正案**:
  - `device_settings_window` 内で `model_pending = draft.model != actual.model` を検出し、**モデル変更が未確定（`Use Settings` 前）の間は USB 操作行（Santec 波長 / EXULUS USB の両方）を無効化**し、注記で `"Click Use Settings before using USB control for the new model."` と案内する。
  - あわせて 834行目の書き戻しも `if draft.model.spec().control == actual.model.spec().control` のときに限定すると安全側で一貫する。

---

### P2（堅牢化：Windows 実機で踏みやすいエッジケース）

#### 2-1. `GetDeviceProductString` の返却長 `len` をスライス上限に反映する
- **箇所**: `crates/slm-device/src/exulus_usb.rs` (550–556行目)
- **内容**: `EXULUS_SE_Control.h` の `GetDeviceProductString(int id, char* buffer, unsigned char* bufferLength)` は `bufferLength` に返却バイト数を書き込む。現状は 256 バイトのゼロ初期化バッファを丸ごと `c_text(&name)` に渡しているためメモリ安全上の問題はないが、`&name[..usize::from(len).min(name.len())]` に対して `c_text` を呼ぶ方が API 契約に忠実（万一 NUL 終端されない場合にも対応できる）。

#### 2-2. `validate_serial` がシリアル番号内の空白を拒否している
- **箇所**: `crates/slm-device/src/exulus_usb.rs` (212–217行目)
- **内容**: 現状 `!serial.bytes().all(|b| b.is_ascii_graphic())` のため、仮に `list()` や `GetDeviceSerialNumber()` が空白を含む識別子を返した場合、`Scan USB` で一覧には出るのに `Read USB` / `Set USB` で拒否される。
- **修正案**: 前後 `trim()` 済みの文字列に対して「空でない・128バイト以下・印字可能 ASCII（`0x20..=0x7E`、制御文字と NUL を禁止）」へ緩める。

#### 2-3. DLL 探索パスのフォールバック候補に `Thorlabs EXULUS` を追加
- **箇所**: `crates/slm-device/src/exulus_usb.rs` (`candidates`, 326–340行目)
- **内容**: 現在は `Program Files\Thorlabs\EXULUS\Bin` と `EXULUS` を探索しているが、インストーラによっては `Thorlabs\Thorlabs EXULUS\Bin` 等のフォルダ名になる場合がある。フォールバック候補に `Thorlabs EXULUS`（＋`Bin`）を追加しておくと、アプリ横にコピーし忘れた場合でも拾いやすい。

---

## 2. リリース前整理（実機テスト抜きチェックリスト）

1. **リポジトリ直下のベンダ配布フォルダを除外／撤去する**
   - 現在リポジトリ直下に `Thorlabs-EXULUS_V1.0.1_Setup/` と `exulus-hd1-4k1-1.0.12/` が置かれており、`.gitignore` にも入っていない。
   - **対応**: リポジトリ外へ移動（または削除）し、再混入防止のため `.gitignore` に以下を追記する。
     ```gitignore
     /Thorlabs-EXULUS_V1.0.1_Setup/
     /exulus-hd1-4k1-1.0.12/
     ```
2. **ローカル検証コマンド（全修正後）**
   - `cargo test --workspace`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`
   - `cargo fmt --all -- --check`
3. **リリース時の確認事項（実機テストを実施するとき用）**
   - `Cargo.toml` のバージョン更新（現行 `1.0.0` → 必要に応じて `1.1.0` 等）
   - `docs/hardware-checklist.md` の未確認項目（EXULUS DLL 実パス、2秒 readback 負荷、EXULUS-4K1 仕様）を実機確認後にチェック

---

## 対応結果（2026-12-09）

macOS でのローカル検証：`cargo test --workspace` 144件合格（3回）、clippy `-D warnings`（macOS と Windows ターゲット）、rustfmt、Windows ターゲットの `cargo check`。GitHub CI ではない。

| # | 対応 | 確認 |
|---|---|---|
| 1-1 | Device Settings でモデル変更が未確定の間は、Santec 波長と EXULUS USB の両方の行を無効化し、「Click Use Settings before using USB control for the new model.」を表示する。`request_wavelength` と `request_exulus` も同じ条件で拒否する。さらに、確定モデルと USB 制御の種類が違うドラフトには読み戻しを渡さず、書き戻しもしない。これにより、Santec の波長が EXULUS のドラフトに混入し、Use Settings で持ち越される既存の問題も直った | GUI テスト `usb_control_waits_for_a_confirmed_model_change_and_readbacks_never_cross` |
| 2-1 | `GetDeviceProductString` の返却長 `len` までをスライスしてから文字列化する | Windows ターゲットの check と clippy のみ |
| 2-2 | `validate_serial` を、前後に空白がない・1–128 バイト・`0x20..=0x7E` に緩めた（内部の空白は可、制御文字と NUL は不可） | `requests_are_checked_before_any_sdk_call` |
| 2-3 | `%ProgramFiles%`（と `ProgramFiles(x86)`）の `Thorlabs\EXULUS` と `Thorlabs\Thorlabs EXULUS`、およびそれぞれの `Bin` を探索候補にした | Windows ターゲットの check と clippy のみ |
| 2章 1 | `.gitignore` に `/Thorlabs-EXULUS_V1.0.1_Setup/` と `/exulus-hd1-4k1-1.0.12/` を追加した。フォルダ自体は移動・削除していない（このフォルダは git リポジトリではない） | — |

追加の発見（同梱 SDK で確認）：
- ヘッダの関数シグネチャとエクスポート名は実装と一致した。
- `EXULUS_HD_Control.dll` は `uart_library_win64.dll` に依存しない（import は HID / SETUPAPI / KERNEL32 / USER32）。依存 DLL の案内を直した。
- 公式 HD デモは各コマンドの後に 500 ms 待つ。open・通信確認・各 Set の後に 200 ms の待機を入れた（実機で要確認）。
