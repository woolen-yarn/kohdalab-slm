# Multi-SLM (Phase 1–3) + 追加機能 実装レビューと修正依頼

- **対象リポジトリ**: `kohdalab-slm`
- **レビュー日**: 2026-12-09
- **対象範囲**: `docs/multi-slm-architecture.md` Phase 1–3 実装、2秒周期再検証、有効数字表示・スナップ、SLM Output プレビュー、GUI Control API（`--gui-api`）
- **レビュー方法**: 全変更ファイルの静的コード監査（テスト未実行のため、修正後は `cargo test` での確認を前提とする）

## 総評

Phase 1–3 の設計要件（9機種 `ModelSpec`、v3 fail-closed 設定移行、機種変更時の `ModeConfirmation` 自動破棄、Apply 時の機種・ラスタ・`max_code` 検証、8-bit PNG 保存）および追加機能（`units.rs` の有効数字処理、`Event::Shown` による出力プレビュー、GUI API の安全境界）は設計どおり丁寧に実装されている。

以下の修正項目（P1: 3件、P2: 5件）について対応を依頼する。

## P1: 優先して修正すべき項目

### 1. GUI API リース中でも `Reset Pattern` ボタンが押せてしまう

- **箇所**: `crates/slm-desktop/src/app/ui.rs` (`App::slm_card`)
- **現状**:
  ```rust
  let reset = f.button_with(
      rect(action_x, y, col_width, H),
      "Reset Pattern",
      connected && self.pending.is_none(),
      Tone::Neutral,
      Some(&format!(
          "Show uniform code {} now",
          self.config.profile.reset_code
      )),
  );
  ```
- **問題**:
  - `App::apply_block()` は「GUI の Apply / Reset 共通ゲート（`device_block` + `api_locked`）」として定義されているが、`slm_card()` の `Reset Pattern` は `self.apply_block()` を見ていない。
  - その結果、GUI API クライアントがリース保持中でも `Reset Pattern` が有効なままになり、リースを解除せずに手動で Reset を送れてしまう。また `self.shut_down` 中も無効化されていない。
- **修正案**:
  - `let apply_block = self.apply_block();` を使い、有効条件を `apply_block.is_none()` に統一する。
  - ホバーヒントも `apply_block` がある場合はその理由（API 制御中であること等）を表示する。
  - 念のため `App::reset_pattern()` 先頭でも `if self.apply_block().is_some() { return; }` のガードを入れる（API からのリセットは別の経路または専用ヘルパを通す）。

### 2. GUI API の `requests` マップが追放されず、長時間運用で肥大化・不整合が起きる

- **箇所**: `crates/slm-desktop/src/app/api.rs` (`Bridge::jobs`, `Bridge::requests`, `Bridge::revoked`)
- **現状**:
  - `bridge.jobs` は `MAX_JOBS = 256` を超えると古いジョブから `pop_front()` で追放される。
  - 一方、`bridge.requests: HashMap<String, String>`（`request_id -> job_id`）からは対応するエントリが削除されない。`bridge.revoked: HashSet<String>` も上限なく増え続ける。
- **問題**:
  - 256 回を超える自動スイープ実行でメモリが無制限に増加する。
  - 追放済みジョブの `request_id` が再送された場合、`bridge.requests.get(rid)` にはヒットするのに `bridge.job(job)` が見つからず、`unknown_job` エラーになる。
- **修正案**:
  - `bridge.jobs.pop_front()` でジョブを追放する際、`requests.retain(|_, jid| jid != &evicted.id)`（またはジョブ側に `request_id: Option<String>` を持たせて `O(1)` で `requests.remove(&rid)`）で同期削除する。
  - `revoked` についても上限（例: `VecDeque` + `HashSet` で直近 256 件を保持）を設けて無制限増加を防ぐ。
- **追加テスト**:
  - 257 件以上ジョブを発行した後に `requests.len() <= MAX_JOBS` であること、および追放済み `request_id` の挙動がエラーにならず一貫していることを確認する単体テスト。

### 3. Windows 2 秒周期再検証のたびにフルフレーム DIB を新規確保・解放している

- **箇所**: `crates/slm-device/src/windows.rs` (`poll()` → `recheck()` → `WM_APP_CHECK` → `verify()` → `readback()`)
- **現状**:
  - 接続中、2 秒ごと（`OUTPUT_CHECK_INTERVAL`）に `WM_APP_CHECK` 経由で `readback()` が走る。
  - `readback()` のたびに `DwmFlush()`、`CreateDIBSection` の新規確保・`BitBlt`・解放を実行している。
- **問題**:
  - WUXGA（1920×1200）で毎回 9.2 MB、4K1（3840×2160）では毎回 **33.2 MB** の DIB バッファを 2 秒ごとに確保・解放するため、長時間の測定中にメモリ断片化や UI 応答低下を招くリスクがある。
- **修正案**:
  - ウィンドウ側（`WindowState` 等）にリードバック用のメモリ DC・`HBITMAP`・ピクセルポインタ（`width`, `height` に紐付け）をキャッシュし、解像度が変わらない限り再利用する。ウィンドウ破棄時（`WM_DESTROY` / `Drop`）にのみ解放する。

## P2: 品質・性能・一貫性の改善項目

### 4. `auto_apply_rows` 有効時に API 実行中のクリックが後追いで発火する

- **箇所**: `crates/slm-desktop/src/app.rs` (`App::select_row`)
- **現状**:
  - `self.auto_apply_rows && self.connected()` かつ `self.pending.is_some()` の場合、`self.queued_row = Some(index)` に積まれる。
- **問題**:
  - API がパターンを適用中（`pending.is_some()`）にユーザーが誤って行をクリックすると `queued_row` が残り、API リース切れ直後に `logic()` がその行を自動 Apply してしまう。
- **修正案**:
  - `if self.auto_apply_rows && self.connected() && !self.api_locked()` に変更する。また API がリースを取得／更新した際に `self.queued_row = None` を明示的にクリアする。

### 5. `control_api.rs` の同時接続上限超過時にエラーを返さず即切断している

- **箇所**: `crates/slm-desktop/src/control_api.rs` (`PEERS = 4` チェック箇所)
- **現状**:
  - `peers >= PEERS` のとき `TcpStream` を accept した直後に無言で drop している。
- **修正案**:
  - 接続上限超過時は即切断する前にプロトコル形式の `busy` エラーレスポンスを返してから閉じる（またはクライアントが原因を判別できるエラーを返す）。

### 6. `worker.rs` の `show()` が毎回フルフレームを `decode_bgrx` している

- **箇所**: `crates/slm-device/src/worker.rs` (`show()`)
- **現状**:
  - Apply ごとに BGRX バッファ全体から `CodeFrame` をデコードして `Event::Shown(ShownFrame)` を送っている（4K1 では 8.3 Mpx）。
- **検討・修正案**:
  - 「実出力バッファのデコード結果を見せる」設計意図を保ちつつ、`SLM Output` ビューが開かれているときだけデコードする、あるいは GUI 側が `Output` ビューに切り替えたタイミングでデコード要求／遅延デコードする形にすると、高速スイープ時（特に 4K1）のワーカースレッド負荷を下げられる。
  - 実装コストとの兼ね合いで、まずは 4K1 での `decode_bgrx` 所要時間を計測し、無視できない場合（例: >10 ms）に遅延デコード化する。

### 7. `EXULUS_HD1` のメタデータ不整合

- **箇所**: `crates/slm-device/src/profile.rs`
- **現状**:
  - `EXULUS_HD1` の `has_phase_stroke_switch` が `false` になっているが、同モデルの `confirm_hint` には Standard mode（2π）/ Extended mode（5.7π @ 532 nm）切替の記載がある。
- **修正案**:
  - 実機仕様（HD1 に位相ストローク切替があるか）に合わせて `has_phase_stroke_switch` と `confirm_hint` の記述を一致させる。

### 8. エクスポート `manifest.json` への `model` 記録

- **箇所**: `crates/slm-core/src/experiment.rs` (`ExperimentDoc::export_into`)
- **現状**:
  - `ExperimentItem` には `model: Option<String>` が追加されたが、エクスポート時の `manifest.json` の各 item には `model` が出力されていない。
- **修正案**:
  - `manifest.json` の各 item オブジェクトに `"model": item.model` を追加する（同一ラスタ・8-bit の HD2 / HD3 / HD4 等をエクスポート結果から判別できるようにするため）。

## 実機ベンチ確認待ち（コード推測で変えない項目）

以下は静的レビューおよび macOS テストでは確定できないため、Windows 実機＋SLM 実機で検証する。

1. **Windows 4K1 での 2 秒リードバック負荷とオーバーレイ検知**: DIB 再利用化後の `DwmFlush` + `BitBlt` 所要時間、および通知・別ウィンドウ重なり時に確実に `Output unknown` へ遷移することの確認。
2. **EXULUS 実機での `Gray8` 応答と位相ストローク切替**: RGB 同一値（`B=G=R=code`）に対する実測位相応答、および Full Wave（2π）⇔ Half Wave / Extended 切替時の実測確認。
3. **EXULUS-4K1 データシート仕様の裏取り**: ピクセルピッチ（3.74 µm）と入力ビット深度（8-bit）の公式仕様書による最終確認。

## 対応結果（2026-12-09）

macOS でのローカル検証：`cargo test --workspace` 130件合格（3回）、clippy `-D warnings`（macOS と Windows ターゲット）、rustfmt、Windows ターゲットの `cargo check`。GitHub CI ではない。

| # | 対応 | 確認 |
|---|---|---|
| 1 | `slm_card` の Reset Pattern を `apply_block()` で有効・無効にし、ヒントに理由を表示。`App::reset_pattern()` も同じゲートで拒否し、API は `reset_pattern_unchecked()` を通す | `gui_api_lease_applies_…`：リース中のボタン操作と `reset_pattern()` 呼び出しで何も送られない |
| 2 | `Job.request_id` を持たせ、`Bridge::push_job` で追放と同時に `requests` から削除。`revoked` は `VecDeque` と併用して直近256件に制限。describe の idempotency に「直近256件」を明記 | `app::api::tests`：266件で `jobs`・`requests` とも256件、残る `request_id` はすべて解決、追放分は両方から消える。`revoked` は256件で頭打ち |
| 3 | リードバック用メモリ DC と DIB をウィンドウスレッドの `READBACK` にキャッシュし、ラスタサイズが変わらない限り再利用。`WM_DESTROY` とサイズ変更時に解放 | Windows ターゲットの check と clippy のみ。実機未確認 |
| 4 | `select_row` の自動 Apply を `!self.api_locked()` で無効化。heartbeat でも `queued_row` を消去（acquire は既存） | 既存テストで退行なし。専用テストなし |
| 5 | 上限超過時は待ち時間100 msでリクエスト行を読み、プロトコル形式の `busy` を返して閉じる | `connection_over_the_peer_limit_gets_a_busy_error` |
| 6 | 計測のみで変更なし。4K1（3840×2160）の `decode_bgrx` は 4–6 ms/frame（Apple Silicon、release と dev とも）で、同じフレームの `encode_bgrx`（7–10 ms）より短い。基準の10 ms 未満 | 一時テストで計測後に削除 |
| 7 | HD1 は Standard / Extended の切替があるため `has_phase_stroke_switch = true`。フィールドの説明を「HD2–HD4 は Full/Half Wave、HD1 は Standard/Extended」に一般化 | `a_phase_stroke_switch_is_always_named_in_the_confirmation`：全機種でフラグと confirm_hint の「(2π)」記載が一致 |
| 8 | `manifest.json` の各 item に `"model"` を追加（不明なら `null`） | export テストで `model` を確認 |

併せて、Windows ターゲットの clippy で見つかった既存の指摘2件を修正した（`windows.rs` の `bool::then` を `then_some` に、`worker::Command` に `large_enum_variant` の allow）。

---

## 追記（2026-12-09、main との統合）

本レビューの API 部分（`app/api.rs` の `Bridge`、旧 `control_api.rs`）は、GitHub の main（v1.0.1）との統合で main 側のリース付き GUI API（`app/control.rs`、`control_lease.rs`、`control_api.rs`）に置き換えた。対応表の API 関連の修正は、その実装には適用されない。モデル固有の指摘（Reset のゲート、HD1 の位相ストローク、manifest の `model`）は引き続き有効である。
