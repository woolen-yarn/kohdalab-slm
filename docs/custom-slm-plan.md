# Phase 4 設計書：Custom SLM モデル対応

2026-12-09

## 1. 目的とスコープ

既存の固定 9 モデル（Santec SLM-200 + Thorlabs EXULUS 全 8 モデル）に加えて、**任意の解像度・ピクセルピッチ・リフレッシュレート・符号化方式を手動定義できる `SlmModel::Custom`** を追加する。

これにより、他社製 SLM（Holoeye, Hamamatsu, Meadowlark, Santec SLM-300 等）や将来登場する未知モデルでも、ソースコードの改変・再ビルドなしで安全ゲート（ディスプレイ検証・モード確認・2秒リードバック・機種間誤送信防止）を保ったまま運用できるようにする。

### スコープ外（今回やらないこと）
- 未知の独自ビットパッキング（当面は検証済みの `PixelEncoding::Gray8`（8-bit, 0–255）および `PixelEncoding::SantecTable6`（10-bit, 0–1023）から選択）
- カスタム USB SDK 制御（`Custom` モデルは常に `DeviceControl::None`）

---

## 2. データモデル設計

### 2.1 `SlmModel::Custom` と `CustomSlmSpec`（`slm-device/src/profile.rs`）

既存の `SlmModel` に `Custom` を追加し、`SlmModel::ALL` の末尾（10番目）に配置する。

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SlmModel {
    // ... 既存 9 モデル ...
    #[serde(rename = "custom")]
    Custom,
}
```

Custom 固有の仕様を保持する構造体を新設する：

```rust
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomSlmSpec {
    /// 表示名（1–64文字、空不可。例: "Holoeye PLUTO-2.1"）
    pub name: String,
    /// 符号化方式（Gray8 または SantecTable6）
    pub encoding: PixelEncoding,
    /// 期待する映像リフレッシュレート [Hz]（例: 60.0, 30.0, 120.0; 10.0..=240.0）
    pub refresh_hz: f64,
}
```

> **解像度とピクセルピッチの置き場所**: 解像度（`raster`）とピクセルピッチ（`optics.pixel_pitch_um`）は既存の `DeviceProfile.generation` がそのまま唯一の真実のソース（Single Source of Truth）になるため、`CustomSlmSpec` に重複させない。

`DeviceProfile` に以下を追加する（既存 config との完全な後方互換を維持）：

```rust
#[serde(default, skip_serializing_if = "Option::is_none")]
pub custom: Option<CustomSlmSpec>,
```

### 2.2 `InputMode::Custom`（`slm-device/src/encoding.rs`）

```rust
#[serde(rename = "custom")]
Custom,
```

- `InputMode::Custom.short()` → `"Custom"`（UI 表示時はプロファイルの `refresh_hz` を併記して `"60 Hz (Custom)"` のように見せる）
- `VideoModeSpec` は現行のまま `Copy` を維持し、`DeviceProfile::video_mode(&self, mode: InputMode) -> Option<VideoModeSpec>` でモデルに応じた `VideoModeSpec` を返す（固定 9 モデルは `self.model.video_mode(mode).copied()`、`Custom` は `self.custom` から `VideoModeSpec { mode: InputMode::Custom, encoding, refresh_hz, label: "Custom (profile refresh)", unsupported_reason: None }` を組み立てる）。

### 2.3 バリデーション（`DeviceProfile::validate`）

- `self.model == SlmModel::Custom` のとき：
  - `self.custom` が `Some(spec)` であること（`None` はエラー）
  - `spec.name.trim()` が 1–64 文字であること
  - `spec.refresh_hz.is_finite() && (10.0..=240.0).contains(&spec.refresh_hz)`
  - `self.generation.raster.width` / `height` が `64..=8192` の範囲内であること
  - `self.generation.max_code == spec.encoding.max_code()` であること
- `self.model != SlmModel::Custom` のとき：
  - `self.custom` は `None` であること（`Some` ならエラー、または `switched_to` で確実にクリア）
  - 既存どおり `raster == model.raster()` と `max_code == model.max_code()` を検証

### 2.4 デフォルト値と切替挙動（`DeviceProfile::for_model` / `switched_to`）

- `DeviceProfile::for_model(SlmModel::Custom)` の初期値：
  - `custom`: `Some(CustomSlmSpec { name: "Custom SLM".into(), encoding: PixelEncoding::Gray8, refresh_hz: 60.0 })`
  - `raster`: `1920 × 1080`, `max_code`: `255`, `pixel_pitch_um`: `8.0`, `default_center_offset_px`: `[0, 0]`, `mapping`: `PhaseMapping::FullScale2Pi`
- `switched_to(SlmModel::Custom)`：
  - 既存の光学系設定（`magnification`, `mount_angle_deg`, `default_stripe_width_px`）は引き継ぎ、USB 読み戻し（`device_wavelength_nm`, `device_phase_raw`, `exulus_usb`）はすべて `None` にクリアする。
- `DeviceProfile` 上の解決ヘルパを統一し、下流（`config.rs`, `worker.rs`, `ui.rs`, `api.rs`）は `model.raster()` / `model.encoding()` / `model.label()` の代わりに以下を使う：
  - `profile.display_label() -> String`（Custom なら `Custom (Holoeye PLUTO-2.1)` のように表示）
  - `profile.effective_encoding() -> PixelEncoding`
  - `profile.default_video_mode() -> VideoModeSpec`
  - `profile.video_mode(mode: InputMode) -> Option<VideoModeSpec>`

---

## 3. 安全ゲート（Fail-Closed）

`Custom` モデルではユーザーが解像度・リフレッシュレート・符号化方式を編集できるため、**これらを変更した後に旧確認のまま誤送信される抜け道**を完全に塞ぐ必要がある。

### 3.1 `ModeConfirmation` の Custom パラメータ束縛（`slm-device/src/config.rs`）

`ModeConfirmation` に任意フィールドを追加する（Config Schema 3 互換を維持）：

```rust
#[serde(default, skip_serializing_if = "Option::is_none")]
pub custom_fingerprint: Option<String>,
```

- `DeviceProfile::custom_fingerprint(&self) -> Option<String>`：
  - `model != Custom` → `None`
  - `model == Custom` → `Some(format!("{}x{}@{:.3}:{}", raster.width, raster.height, refresh_hz, encoding_id))`
- `AppConfig::input_mode_confirmation()`：
  - 既存の `monitor_device_path` / `model` / `encoding` / `supported` チェックに加え、
  - `confirmation.custom_fingerprint == self.profile.custom_fingerprint()` を要求する。
- **効果**: `Custom` の解像度・リフレッシュレート・符号化方式のいずれかを 1 つでも変更して `Use Settings` を押すと、既存の `confirmed_mode` が自動的に失効し、再確認するまで `Connect` がブロックされる。
  - さらに `Device Settings` の `Use Settings` 時にも `custom_fingerprint` が変化していれば `self.config.output.confirmed_mode = None` とし、ログに再確認が必要な旨を出す。

### 3.2 実験アイテムの適用前照合（`slm-device/src/worker.rs`）

既存の `Worker::apply()` の照合条件：
- `profile.raster == active.raster`
- `profile.max_code == active.max_code`
- `model.is_some_and(|m| m != active_model.id())`

これは `Custom` に対してもそのまま有効に機能する（`Custom` で作ったアイテムは `model: Some("custom")` かつ作成時の `raster` と `max_code` を保持するため、他機種との混在も、異なる解像度／ビット深度の Custom 設定同士の混在も送信前に拒否される）。

---

## 4. UI・Demo・API 設計

### 4.1 `Device Settings`（`crates/slm-desktop/src/app/ui.rs`）

Model コンボで `Custom SLM` を選択した場合のみ、USB 制御欄の代わりに以下の編集行を表示する（`Disconnected` のみ編集可）：

1. **Name**: テキスト入力（例: `Custom SLM`）
2. **Resolution**: `Width` × `Height` 整数入力（64–8192 px）
3. **Encoding**: コンボボックス（`8-bit gray (R = G = B)` / `10-bit RGB (Santec Table 6)`）
   - 変更時に `generation.max_code`、`generation.calibration.code_period`（`FullScale2Pi` 時）、`reset_code` を自動で同期・クランプする。
4. **Refresh**: 数値入力（10–240 Hz、単位 `Hz`）

`Device` カード・`Applied` テーブル：
- カード見出し・`Applied` の `model` 行には `profile.display_label()`（例: `Custom (Holoeye PLUTO-2.1)`）を表示する。
- `Mode` コンボには `Custom (<refresh_hz> Hz · <encoding>)` を表示する。
- 確認ヒント（`confirm_hint`）には `"Verify resolution, refresh rate, bit depth, and panel settings on the SLM; close any vendor software."` を表示する。

### 4.2 Demo バックエンド（`crates/slm-device/src/demo.rs`）

- 既存のデモディスプレイ（Primary / SLM-200 1920×1200@60 / EXULUS-SE1 1920×1080@60 / EXULUS-4K1 3840×2160@30）に加えて、`DemoControl` 上で `Custom` のデフォルト（1920×1080@60）に一致するディスプレイ、またはテストから任意の解像度・リフレッシュレートのデモディスプレイを追加できるようにする（既存 `demo_displays()` のインデックスを壊さないよう末尾または `DemoControl` 経由で設定）。
- `--demo-capture` の `model:custom` にも対応させる。

### 4.3 GUI API（`crates/slm-desktop/src/app/api.rs`）

- `control.status` / `control.config` は既存の `profile` JSON をそのまま返すため、`model: "custom"` と `custom: { name, encoding, refresh_hz }` が自動的に公開される（GUI-only 境界は維持）。

---

## 5. テスト計画

1. **プロファイル検証（`slm-device/src/profile.rs`）**
   - `DeviceProfile::for_model(SlmModel::Custom)` が `validate()` を通ること。
   - `custom: None`、空の `name`、範囲外の `raster`（32×32 や 9000×9000）、範囲外の `refresh_hz`（0 Hz, 300 Hz, NaN）、`max_code` と `encoding` の不一致がすべて `validate()` で拒否されること。
   - 非 `Custom` モデルに `custom: Some(...)` が入っている設定ファイルが `validate()` で拒否されること。
   - `switched_to` で Santec / EXULUS ↔ Custom 間を切り替えた際、USB 読み戻しと `custom` が相互汚染しないこと。
2. **モード確認の失効テスト（`slm-device/src/config.rs`）**
   - `Custom` で確認した後、①解像度を変更、②リフレッシュレートを変更、③符号化方式（Gray8 ↔ SantecTable6）を変更した場合に、いずれも `confirmed_mode()` が `None` になること。
   - `name` のみ変更した場合は確認が維持されること（または再確認不要であること）。
   - 既存の Schema 3 設定ファイル（`custom`・`custom_fingerprint` フィールドなし）が従来どおり読み込めること。
3. **ワーカー E2E テスト（`slm-device/src/worker.rs`）**
   - `Custom`（例: 1280×1024 @ 60 Hz, Gray8 および 1920×1200 @ 60 Hz, SantecTable6）で Connect → Reset → SingleWave Apply → Disconnect まで完走すること。
   - 解像度不一致・リフレッシュレート不一致のディスプレイが接続時に拒否されること。
   - 異なる解像度／符号化方式の `Custom` アイテムや他モデルのアイテムが `Apply` 時に拒否され、前の出力が維持されること。
4. **GUI テスト（`slm-desktop/src/gui_tests.rs`）**
   - `Device Settings` で `Custom SLM` を選択し、解像度・符号化方式・リフレッシュレートを編集して `Use Settings` を押すと、`max_code`・`uniform_code` のクランプと `confirmed_mode` のクリアが正しく動くこと。
5. **クロスコンパイル・Lint**
   - `cargo test --workspace`、macOS / `x86_64-pc-windows-gnu` の `clippy -D warnings`、`rustfmt`。

---

## 6. 実装状況（2026-12-09）

本書どおり実装した。実機では未検証。

- `profile.rs`：`SlmModel::Custom`（`ALL` の10番目、serde 名 `custom`）、`SlmFamily::Custom`、`CustomSlmSpec`（既定値 `Custom SLM` / `Gray8` / 60 Hz）、`DeviceProfile::custom`。補助関数として `display_label`、`effective_encoding`、`video_modes`、`video_mode`、`default_video_mode`、`custom_fingerprint`（`"{w}x{h}@{hz:.3}:{encoding id}"`）、`set_custom_encoding` を追加した。§2.3 の検証規則も実装した。
- `encoding.rs`：`InputMode::Custom`（`"custom"`）、`PixelEncoding::ALL`、`PixelEncoding::id`。
- `config.rs`：`ModeConfirmation::custom_fingerprint` と `ModeConfirmation::for_profile` を追加した。`input_mode_confirmation` はフィンガープリントの一致を要求し、モードの照合にプロファイルを使う。`confirmed_video` は値（`VideoModeSpec`）を返す。従来の `new` で作った Custom の確認は、フィンガープリントがないため無効になる。
- `worker.rs`：`resolve_video` がプロファイルからモードを解決する。適用前の照合は既存のまま（ラスタ・`max_code`・`model`）。
- `demo.rs`：`extra_demo_display(n, w, h, hz)`。既定の Custom（1920×1080 @ 60）は EXULUS-SE1 のデモディスプレイを使う。`--demo-capture … model:custom` にも対応した。
- GUI：Device Settings に Name、Resolution、Encoding、Refresh の行を追加した。Use Settings でフィンガープリントが変わると確認を消し、警告をログに出す。表示名は SLM カード見出し・Applied 表・`control.config` の `model_label` に使う。モード欄は `Custom (60 Hz · 8-bit gray …)` と表示し、確認ヒントは §4.1 の文言にした。
- テスト：`profile::tests::custom_profiles_are_validated_and_switch_cleanly`、`config::tests::custom_confirmation_is_bound_to_raster_refresh_and_encoding`、`worker::tests::custom_slms_round_trip_and_refuse_mismatched_displays_and_patterns`（1280×1024 Gray8 と 1920×1200 SantecTable6、解像度・リフレッシュ不一致の拒否、他設定・他機種のアイテムの拒否）。`every_model_round_trips_on_its_demo_display` も Custom を含む。GUI テストは `custom_slm_settings_clamp_codes_and_clear_the_mode_confirmation`。

> 追記（main との統合後）：§4.3 の `app/api.rs` は main の GUI API（`app/control.rs`、`control_api.rs`）に置き換わった。`control.config` の `profile.model_label` と `profile.custom`、`control.status` の `native.model_label` が Custom SLM の表示名と設定を返す。
