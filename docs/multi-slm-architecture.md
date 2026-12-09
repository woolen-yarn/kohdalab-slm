# マルチSLM対応アーキテクチャ設計・再監査レポート（Santec + Thorlabs EXULUS 全世代）

2026-12-09

## 1. 目的とスコープ

`kohdalab-slm` を **Santec SLM-200** および **Thorlabs EXULUS シリーズ全世代（現行モデル＋廃番・旧世代モデル）** で安全かつ統一的に運用できる構成へ引き上げる。また、将来的に他社SLM（Santec SLM-300、Holoeye、Hamamatsu等）やカスタム仕様のSLMを追加する際も、安全ゲートやUIを壊さずに拡張できる **Capability駆動設計** を定義する。

本ドキュメントは以下をまとめたものである。

1. 現状の `EXULUS-SE1` 実装に対する再監査結果（安全性の抜け・状態不整合・Santec前提の残存箇所）
2. Thorlabs EXULUS 全世代の仕様マトリクスと、異機種共存で破綻しやすい構造的ポイント
3. Capability駆動アーキテクチャおよびスキーマ設計
4. 段階的な実装ロードマップと検証計画

---

## 2. 現状実装（EXULUS-SE1対応）の再監査結果

現状の実装は `PixelEncoding::Gray8` と `SlmModel::ThorlabsExulusSe1` の切り出し自体は簡潔だが、**Santec SLM-200 前提の安全装置・UI・データ構造**が残っている。特に 1920×1200 解像度の `EXULUS-HD2 / HD3 / HD4` や 30 Hz 駆動の `EXULUS-4K1` を追加すると、以下の箇所で誤出力のすり抜けや破綻が発生する。

### 優先度：高（安全ゲート・誤出力リスク）

| # | 該当箇所 | 問題内容 | 影響 |
|---|---|---|---|
| **H-1** | `crates/slm-device/src/config.rs` (`ModeConfirmation`)<br>`crates/slm-desktop/src/app/ui.rs` | `ModeConfirmation` が `monitor_device_path` と `InputMode` のみを保持し、**`SlmModel` と `PixelEncoding` に紐付いていない**。モデル切替時にも確認状態がクリアされない。 | 1920×1200 の EXULUS-HD2〜HD4 と Santec SLM-200 は解像度・60 Hz が完全一致するため、モデル切替後に再確認なしで **10-bit Table 6 ⇔ 8-bit Gray8 の誤送信**がすり抜ける。 |
| **H-2** | `crates/slm-device/src/profile.rs` (`DeviceProfile::validate`) | `max_code` の整合性は検証しているが、**`self.generation.raster == self.model.raster()` の検証が抜けている**。 | 手動編集や不整合な設定ファイルで `model: thorlabs_exulus_se1` かつ `1920×1200` のような状態が通ってしまう。 |
| **H-3** | `crates/slm-device/src/worker.rs` (`Worker::apply`, 339–357行目) | 適用前のプロファイル不一致チェックが `PatternSpec::Uniform` を除外しており、`ImportedCsv` も解像度とコード上限しか見ない。また `GenerationProfile` に作成時の機種／エンコーディング情報がない。 | Santec 用に作成した `Uniform code 100`（≒0.2π）や 0–255 範囲の CSV を 1920×1200 の EXULUS-HD2 に適用すると、`100 <= 255` かつ解像度一致のため**素通りして 100/255 ≒ 0.78π として誤出力**される。 |

### 優先度：中（状態不整合・仕様の混線）

| # | 該当箇所 | 問題内容 | 影響 |
|---|---|---|---|
| **M-1** | `crates/slm-device/src/encoding.rs` (`InputMode`)<br>`crates/slm-device/src/display.rs` (`check_output`) | `InputMode` が `Hz60` / `Hz120` 固定で、`video_refresh_hz()` が常に `60.0` を返す。 | **30 Hz の EXULUS-4K1 は接続自体が必ずブロックされる**。 |
| **M-2** | `crates/slm-desktop/src/app/ui.rs` (496–503行目)<br>`crates/slm-device/src/display.rs` (175行目) | EXULUS 選択中でも Mode 欄に **`120 Hz (Santec Table 7, not supported)`** が出現し、未確認時のブロック文言にも `(60 Hz; Santec: Table 6)` が残る。 | オペレーターの混乱・誤確認の原因になる。 |
| **M-3** | `crates/slm-desktop/src/app.rs` (`load_config`)<br>`crates/slm-desktop/src/app/ui.rs` (`device_settings_window`) | `Use Settings` 時のみ `uniform_code` / `sweep` をクランプしており、**`load_config()` 時はクランプされない**。またモデル変更時に Single/Multi フォームの `center_offset_px` に旧機種の値（例：`[-16, 110]`）が残る。 | 設定読込直後にフォームが範囲外エラーになったり、別解像度パネルに旧中心オフセットが暗黙適用される。 |
| **M-4** | `crates/slm-device/src/profile.rs` (`switched_to`) | Santec USB の読み戻し値（`device_wavelength_nm`, `device_phase_raw`）が EXULUS プロファイルへそのままコピーされる。 | EXULUS 運用中の `config.json` やセッションログ（JSONL）に Santec の波長・位相生値が記録され続け、実験監査ログが汚染される。 |
| **M-5** | `crates/slm-core/src/pattern.rs` (`PhaseMapping`) | `SantecFullScale` の命名が EXULUS にも流用されている。また `(p.rem_euclid(TAU) / TAU * max_code).round()` は `2π` 付近を `255` に写す（0–255 両端使用）一方、`Notebook`（`code_period = 256`）は `mod 256` で折り返す。 | 8-bit では 1/256（約 0.4%）のスケール差が出るため、実機 LUT が「0–255 = 0–2π」か「256 等分」かをドキュメントと実機手順で明示・照合する必要がある。 |

### 優先度：低（UI・ファイル出力・ドキュメント）

- `crates/slm-core/src/experiment.rs`、`crates/slm-desktop/src/app.rs` / `ui.rs` で CSV 種別・ダイアログフィルタが常に `"Santec CSV"` と表記されている。
- Thorlabs EXULUS 純正ソフト（File Mode）が読み込むのは **8-bit グレースケール PNG/BMP/JPEG** である。現行の `Save PNG…` は選択中カラーマップ（Viridis / Rainbow 等）で着色されるため、純正ソフトとの比較検証用にカラーマップ非依存の生コード 8-bit グレースケール PNG 書き出し経路が望ましい。
- 右パネル `Applied` テーブル（`ui.rs` `applied_fields`）に `model` / `encoding` が表示されていない。
- `README.md` の安全ルール記述に `"not 1920 × 1200"` の旧文言が残存している。

---

## 3. 対応機種マトリクス（Santec + Thorlabs EXULUS 全世代）

Thorlabs 公式仕様・マニュアルに基づき、現行ラインナップおよび廃番・旧世代モデルを網羅する。

| `SlmModel` (`serde` 名) | 区分 | 解像度 (W×H) | ピッチ | 階調 / 符号化 | 映像リフレッシュ | 設計波長 / 基準位相範囲 | 本体側設定・USB SDK系統 |
|---|---|---|---|---|---|---|---|
| `santec_slm_200`<br>**Santec SLM-200** | 現行 | 1920 × 1200 | 8.0 µm | 10-bit (0–1023)<br>`SantecTable6` | **60 Hz**<br>*(120 Hz Table 7 未対応)* | 450–1600 nm<br>本体設定で 2π | Santec USB SDK（波長・最大位相読み書き） |
| `thorlabs_exulus_se1`<br>**Thorlabs EXULUS-SE1** | 現行 | 1920 × 1080 | 6.3 µm | 8-bit (0–255)<br>`Gray8` | **60 Hz** | 400–850 nm<br>2π @ 633 nm | 現行 EXULUS ソフト系統、USB-C、トリガなし |
| `thorlabs_exulus_hd2`<br>**Thorlabs EXULUS-HD2** | 現行 | 1920 × 1200 | 8.0 µm | 8-bit (0–255)<br>`Gray8` | **60 Hz** | 400–850 nm<br>Full 2π / Half π @ 633 nm | 現行 EXULUS SDK（USB 2.0）、Full/Half Wave、Flip、SMAトリガ |
| `thorlabs_exulus_hd2hp`<br>**Thorlabs EXULUS-HD2HP** | 現行 | 1920 × 1200 | 8.0 µm | 8-bit (0–255)<br>`Gray8` | **60 Hz** | 400–850 nm<br>Full 2π / Half π @ 633 nm (30 °C) | 同上（液冷高出力版、チラー併用前提） |
| `thorlabs_exulus_hd3`<br>**Thorlabs EXULUS-HD3** | 現行 | 1920 × 1200 | 8.0 µm | 8-bit (0–255)<br>`Gray8` | **60 Hz** | 650–1100 nm<br>Full 2π / Half π @ 1064 nm | 現行 EXULUS SDK（USB 2.0）、Full/Half Wave、Flip、SMAトリガ |
| `thorlabs_exulus_hd3hp`<br>**Thorlabs EXULUS-HD3HP** | 現行 | 1920 × 1200 | 8.0 µm | 8-bit (0–255)<br>`Gray8` | **60 Hz** | 650–1100 nm<br>Full 2π / Half π @ 1064 nm (30 °C) | 同上（液冷高出力版） |
| `thorlabs_exulus_hd4`<br>**Thorlabs EXULUS-HD4** | 現行 | 1920 × 1200 | 8.0 µm | 8-bit (0–255)<br>`Gray8` | **60 Hz** | 1550 nm<br>Full 2π / Half π @ 1550 nm | 現行 EXULUS SDK（USB 2.0）、Full/Half Wave、Flip、SMAトリガ |
| `thorlabs_exulus_hd1`<br>**Thorlabs EXULUS-HD1** | 旧世代 | 1920 × 1080 | 6.4 µm | 8-bit (0–255)<br>`Gray8` | **60 Hz**<br>*(180 Hz Frame Boost 未対応)* | 400–850 nm<br>2π @ 633 nm (標準) / 5.7π @ 532 nm (拡張) | 旧 Spatial Light Modulator ソフト系統、USB 2.0 |
| `thorlabs_exulus_4k1`<br>**Thorlabs EXULUS-4K1 (/M)** | 廃番 | 3840 × 2160 | 3.74 µm | 8-bit (0–255)<br>`Gray8` | **30 Hz** | 400–850 nm<br>2π @ 633 nm | 旧 Spatial Light Modulator ソフト系統、USB 2.0、SMAトリガ |

> **注記**：`EXULUS-4K1` と `EXULUS-4K1/M` は筐体タップ穴（インチ / ミリ）のみの違いであり、光学・映像仕様は同一のため1モデルとして扱う。

---

## 4. 新アーキテクチャ設計（Capability 駆動）

機種が増えるたびに UI・ワーカー・ディスプレイ検証に `match model { ... }` を散在させると破綻する。**「機種ごとの仕様差はすべて `ModelSpec` に閉じ込め、下流（エンコーダ・検証・ワーカー・UI）は Capability のみを見る」**構造へ刷新する。

### 4.1 機種仕様テーブル (`ModelSpec`)

`slm-device/src/profile.rs` に以下の静的な仕様構造体を導入し、`SlmModel::spec(self) -> &'static ModelSpec` を唯一の真実のソース（Single Source of Truth）とする。

```rust
pub struct ModelSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub family: SlmFamily, // Santec | ThorlabsExulusCurrent | ThorlabsExulusLegacy
    pub raster: Raster,
    pub default_pixel_pitch_um: f64,
    pub default_center_offset_px: [i32; 2],
    pub video_modes: &'static [VideoModeSpec],
    pub control: DeviceControl,
    pub has_phase_stroke_switch: bool, // HD2/HD2HP/HD3/HD3HP/HD4: true
    pub has_panel_flip_setting: bool,  // EXULUS 全機種: true
    pub full_scale_note: &'static str,
    pub confirm_hint: &'static str,
}

pub struct VideoModeSpec {
    pub mode: InputMode,
    pub encoding: PixelEncoding,
    pub refresh_hz: f64,
    pub label: &'static str,
    pub supported: bool,
    pub unsupported_reason: Option<&'static str>,
}

pub enum DeviceControl {
    None,
    SantecUsbWavelength,
    // 将来拡張:
    // ThorlabsExulusUsb { sdk_gen: ExulusSdkGen },
}
```

### 4.2 `InputMode` とリフレッシュレート検証の汎用化

`InputMode` を以下のように拡張し、期待リフレッシュレートと符号化方式を **モデル＋モードの組（`VideoModeSpec`）** から解決する。

- `InputMode::Hz30`（`30hz`）：EXULUS-4K1（`30.0 Hz`, `Gray8`）
- `InputMode::Hz60`（`60hz`）：Santec SLM-200（`60.0 Hz`, `SantecTable6`）、EXULUS SE1 / HD1 / HD2 / HD2HP / HD3 / HD3HP / HD4（`60.0 Hz`, `Gray8`）
- `InputMode::Hz120`（`120hz`）：Santec Table 7（未対応として明示拒否）
- `InputMode::Hz180`（`180hz`）：EXULUS-HD1 Frame Boost（RGB 3フレーム詰め込み。実機未検証のため未対応として明示拒否）

これにより：
- UIの Mode コンボボックスには `model.spec().video_modes` だけが表示され、EXULUS に Santec Table 7 が出る問題が構造的に消滅する。
- `display::check_output` は `OutputRequirements { width, height, expected_refresh_hz, mode_supported }` を受け取り、4K1 の 30 Hz（±0.5 Hz 許容）と他機種の 60 Hz を同じロジックで検証する。

### 4.3 安全ゲートの強化（同解像度・異機種の衝突防止）

1. **`DeviceProfile::validate()` の厳格化**
   - `self.generation.raster == self.model.raster()` を必須検証する。
   - `self.generation.max_code == encoding.max_code()` を必須検証する。
2. **`ModeConfirmation` のモデル／エンコーディング束縛（Config Schema v3）**
   - `ModeConfirmation` に `model: Option<SlmModel>` と `encoding: Option<PixelEncoding>` を追加する。
   - `AppConfig::input_mode_confirmation()` は `monitor_device_path` に加え、`model == Some(self.profile.model)` かつ `encoding == Some(expected_encoding)` かつ `mode` がその機種でサポート済みであることを要求する。
   - 旧 Schema v1/v2 の `confirmed_mode` は `model: None` として読み込まれ、自動的に「未確認（再確認が必要）」となる（安全側フェイルクローズ）。
   - GUI でモデルを切り替えた瞬間、`config.output.confirmed_mode = None` とし、再確認を必須化する。
3. **実験アイテムの機種互換性保護（`ExperimentItem` / `worker.rs`）**
   - `GenerationProfile`（または `ExperimentItem`）に `#[serde(default)] pub model_hint: Option<String>`（`SlmModel` のシリアライズ名、旧ファイルでは `None`）または `max_code` ベースの厳格検証を導入する。
   - `worker.rs` の `apply()` において、**`Uniform` および `ImportedCsv` を含むすべてのソース**に対して：
     - `item.profile.raster == active.raster`
     - `item.profile.max_code == active.max_code`
     - `model_hint` が記録されている場合は `model_hint == Some(active_model_id)`
     を検証し、不一致なら送信前に拒否して直前の出力を維持する。
4. **本体側「見えない状態」への対策（HD2/HD3/HD4/HD1/4K1）**
   - EXULUS-HD2〜HD4 系は本体に **Phase Stroke（Full Wave 2π / Half Wave π）** と **Panel Flip** を保持するため、HDMI 出力のみでは検知できない。
   - まずは `ModeConfirmation` のチェック欄・ツールチップに機種別の必須確認事項を提示する（例：HD2/3/4 なら「Thorlabs EXULUS ソフトで Full Wave (2π)・Flip OFF を確認し、ソフトを終了した」）。
   - 将来 Phase 4 で `DeviceControl::ThorlabsExulusUsb` を実装すれば、Connect 前に USB 経由で Phase Stroke と Flip 状態を読み出して自動検証できる。

### 4.4 位相マッピング・設定切替・ファイル出力の整理

- **`PhaseMapping` の名称整理**
  - `PhaseMapping::SantecFullScale` は実態に合わせて `FullScale2Pi` へ整理し、`#[serde(rename = "full_scale_2pi", alias = "santec_full_scale")]`（または後方互換を優先して当面 `rename = "santec_full_scale"` のまま Rust 型名・UI表記のみ中立化）で既存 JSON を壊さないようにする。
- **設定切替とロード時の状態同期**
  - `App::sync_drafts_to_profile(&mut self, reset_center: bool)` を共通ヘルパーとして用意し、`Use Settings` と `load_config()` の両方から呼ぶ。
  - `uniform_code` と `sweep.start` / `sweep.end`（`UniformCode` 時）を `0..=max_code` へクランプする。
  - `switched_to()` は `DeviceControl::SantecUsbWavelength` を持たない機種へ切り替える際、`device_wavelength_nm` / `device_phase_raw` を `None` にクリアする（セッションログへの異機種データ混入を防止）。
- **CSV / PNG 出力の汎用化**
  - CSV ラベルを `"Pattern CSV (Y/X)"` へ中立化（フォーマット自体は既存の `Y/X` 形式を維持）。
  - 8-bit 機種（`max_code == 255`）向けに、カラーマップを適用しない **生コード 8-bit グレースケール PNG**（Thorlabs EXULUS 純正ソフト File Mode へ直接読み込んで照合できる形式）を書き出せるようにする。
- **右パネル `Applied` テーブル**
  - `model`、`encoding`、`raster` を表示し、現在どの仕様で出力しているかを常時確認できるようにする。

### 4.5 4K（3840 × 2160）対応時のパフォーマンス設計

`EXULUS-4K1` は 3840 × 2160（8,294,400 画素）となり、SLM-200（2,304,000 画素）の **3.6 倍** のデータ量になる。

- **BGRX フレームバッファ**：1 フレームあたり約 **33.2 MB**。
- **`windows.rs` のデスクトップリードバック**：毎回の `show()` で `BitBlt` + 全画素比較を行うため、33.2 MB のメモリ比較が走る。Release ビルドでは数ミリ秒〜十数ミリ秒で完了する見込みだが、Debug ビルドや低スペック PC では体感遅延になり得る。
- **対策**：
  - `slm-core` のレンダリングおよび `encoding.rs` の `encode_bgrx` は既存どおり `[profile.dev.package.slm-core] opt-level = 2` に加え、`slm-device` も必要に応じて最適化対象にする。
  - `windows.rs` のリードバック比較は `chunks_exact(4)` の 1 画素ずつ比較を `u32` マスク比較（上位 8 bit の X チャンネルを無視して `0x00FF_FFFF` マスクで比較）にするとシンプルかつ高速化できる。
  - プレビュー用テクスチャ（`preview.rs`）は 4K 生画像をそのまま GPU へ転送しても現代の GPU なら扱えるが、UI レスポンスが重い場合は表示用のみダウンサンプリングする余地を残す（ただし `CodeFrame` と SHA-256 ダイジェストは必ずネイティブ解像度で計算する）。

---

## 5. 実装ロードマップと検証計画

### Phase 1：安全ゲートと現行バグの修正（最優先）
1. `DeviceProfile::validate()` に `raster == model.raster()` 検証を追加。
2. `ModeConfirmation` に `model` / `encoding` を追加し、モデル変更時にクリア。
3. `worker.rs` の `apply()` で `Uniform` / `ImportedCsv` を含む `raster`・`max_code`・機種整合性チェックを厳格化。
4. `switched_to()` で非 USB 機種への Santec 読み戻し値コピーを廃止。
5. `load_config()` でのフォーム値クランプ共通化。

### Phase 2：Capability 駆動化と Thorlabs EXULUS 全世代の実装
1. `ModelSpec` / `VideoModeSpec` / `DeviceControl` を `slm-device` へ導入。
2. `InputMode` に `Hz30`（4K1）および `Hz180`（HD1 Frame Boost, unsupported）を追加し、`display::check_output` を機種駆動のリフレッシュレート検証へ移行。
3. `SlmModel` に **EXULUS-HD2 / HD2HP / HD3 / HD3HP / HD4 / HD1 / 4K1** を追加。
4. `demo.rs` に 1920×1200（Santec / HD2–HD4）、1920×1080（SE1 / HD1）、3840×2160 @ 30 Hz（4K1）のデモディスプレイを追加し、全モデルを macOS / Windows のデモ環境で E2E テスト可能にする。

### Phase 3：UI・ファイル出力・ドキュメントの整備
1. `ui.rs` の Mode 選択・確認チェックリスト文言・`Applied` テーブルを `ModelSpec` 駆動に統一。
2. 8-bit 機種向けの生コードグレースケール PNG 書き出しを追加、CSV ラベルを中立化。
3. `docs/hardware-checklist.md` に HD2〜HD4（Full/Half Wave・Flip 確認）、HD1、4K1（30 Hz 確認）の実機手順を追記し、`README.md` の旧記述を更新。

### Phase 4（将来拡張）：Thorlabs USB SDK 連携 & カスタム SLM
- 現行 Thorlabs EXULUS SDK（C++/Python）を Santec と同様の別プロセスヘルパー（タイムアウト・再試行なし）でラップし、Phase Stroke（Full/Half Wave）と Flip 状態の読み取り／設定に対応。
- 将来の未知機種向けに、解像度・ピッチ・ビット深度・リフレッシュレート・符号化方式を手動定義できる `Custom` モデル枠を検討。

### 自動テスト・実機検証チェック項目
- **異機種誤送信ブロックテスト**：Santec SLM-200（1920×1200）と EXULUS-HD2（1920×1200）の間で、①モデル切替後に旧 `ModeConfirmation` で Connect が拒否されること、②Santec 作成の `Uniform code 100` と CSV が HD2 接続中に拒否されること、③逆方向も拒否されること。
- **30 Hz / 60 Hz 検証テスト**：EXULUS-4K1 が 30 Hz ディスプレイで接続でき、60 Hz ディスプレイでは `BlockReason::Refresh` で拒否されること。
- **全モデルラウンドトリップテスト**：全 9 モデルの `DeviceProfile::for_model` が `validate()` を通り、Demo バックエンドで Connect → Reset → SingleWave Apply → Disconnect まで完走すること。
- **4K 性能計測**：3840×2160 の SingleWave / MultiWave 生成・エンコード・デコードの所要時間を計測し、実用上問題ないことを確認すること。

---

## 6. 参照資料

- [Thorlabs 空間光変調器 (SLM) 製品一覧（EXULUS-SE1, HD2, HD3, HD4）](https://www.thorlabs.co.jp/ja/spatial-light-modulators)
- [Thorlabs EXULUS ソフトウェア・SDK ページ（現行・旧世代の対応区分）](https://www.thorlabs.co.jp/ja/software-pages/exulus)
- [EXULUS-HD2 / HD2HP / HD3 / HD3HP / HD4 User Guide (Rev K, Oct 2025)](https://nano.nau.edu/Manuals_and_Specs/Thorlabs_EXULUS_Spatial_Light_Modulator_Manual.pdf)
- [Thorlabs EXULUS-HD1 発表資料](https://www.thorlabs.com/press-releases/88)
- [Thorlabs EXULUS-4K1 製品ページ（2023年廃番）](https://www.thorlabs.com/item/EXULUS-4K1)

---

## 7. 実装状況（2026-12-09）

Phase 1〜3 を実装した。Phase 4 のうち Thorlabs USB SDK 連携（HD2–HD4・SE1）は `docs/thorlabs-usb-sdk-plan.md` に沿って実装済み（実機未検証）。`Custom` モデルも `docs/custom-slm-plan.md` に沿って実装済み（実機未検証）。

| 項目 | 実装 | 主な箇所 |
|---|---|---|
| H-1 確認の機種束縛 | `ModeConfirmation` に `model` / `encoding`（Config Schema 3）。機種・符号化・対応モードが一致しない確認、Schema 1〜2 の確認は未確認扱い。機種変更で確認を削除 | `config.rs`, `app.rs` (`model_changed`) |
| H-2 raster 検証 | `DeviceProfile::validate()` が `raster == model.raster()` を要求 | `profile.rs` |
| H-3 適用前の照合 | Uniform・CSV を含む全ソースで raster・`max_code`、記録があれば機種 ID を照合。新規アイテムは `ExperimentItem.model` に機種 ID を記録 | `worker.rs` (`apply`), `experiment.rs` |
| M-1 / M-2 モード | `InputMode` に `Hz30` / `Hz180`。期待リフレッシュレートと符号化は `VideoModeSpec`（機種＋モード）から解決。Mode 欄は機種のモードのみ表示 | `encoding.rs`, `display.rs`, `ui.rs` |
| M-3 フォーム同期 | `sync_drafts_to_profile` を Use Settings とロードで共用（コードのクランプ、機種変更時の中心リセット） | `app.rs` |
| M-4 USB 読み戻し | 同じ `DeviceControl` を持つ機種間でのみ引き継ぐ | `profile.rs` (`switched_to`) |
| M-5 位相マッピング | `PhaseMapping::FullScale2Pi`（serde 名 `santec_full_scale` は互換のため維持）。0–255 と 256 等分の差は README・実機手順に明記 | `pattern.rs`, README |
| 低優先度 | CSV 表記を `Pattern CSV (Y/X)` に中立化、8-bit 生コード PNG（`Gray…`）、Applied 表に model / raster / encoding | `preview.rs`, `heatmap.rs`, `ui.rs` |
| §4.5 4K | dev ビルドで `slm-device`・`sha2` を最適化、readback を `u32` マスク比較に変更。計測値は README | `Cargo.toml`, `windows.rs` |

追加した変更（本書の範囲外、ユーザー要望）:

- 接続中は 2 秒ごとに表示中フレームを再検証（Windows: ウィンドウ形状と desktop readback）。不一致なら出力を隠して Output unknown にする。
- 換算値・表示値は有効数字 6 桁で表示し、単位切替時の換算値は有効数字 12 桁に丸めて保存する（浮動小数点誤差の蓄積防止）。

仕様の確認結果（§3 の表に対する訂正）:

- HD2 / HD2HP / HD3 / HD3HP / HD4 は User Guide Rev K（pp. 41–42）で全項目を確認した。
- HD1 は製品ページで確認した。Extended Mode は製品ページでは 4.7π @ 532 nm で、本書の 5.7π と食い違う（第三者の記事が 5.7π）。本アプリは Standard Mode（2π）のみを前提とする。
- EXULUS-4K1 の 3840 × 2160・30 Hz・2π @ 633 nm は Thorlabs 廃番ページの検索抜粋のみで確認した。3.74 µm は販売代理店の掲載値で、8 bit は同系列からの推定である。いずれも実機で確認が必要。
- HDMI の階調がどのチャンネルで読まれるかは、どのガイドにも記載がない（本アプリは R = G = B で送る）。
