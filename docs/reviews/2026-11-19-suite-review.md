# KohdaLab SLM シリーズ横断レビュー

レビュー日: 2026-11-19。対象は現在のローカルソース。Fable 5.2 High、Opus 5.5 MediumにClaude Codeから独立レビューを依頼し、Codexが主要な指摘をコードとMacデモ画面で確認した。比較対象は同階層のkohdalab-trkr、kohdalab-iv、kohdalab-ple、kohdalab-camera、kohdalab-shutter。配布済みバイナリとローカルソースの一致までは確認していない。

今回は調査のみ。アプリのソース修正、実機接続、デプロイは行っていない。前回の76テスト通過を今回の再実行結果とは扱わない。GUIで再現した項目とコード上の指摘を区別する。

## 優先して修正する項目

| ID | 優先度 | 問題・利用者への影響 | 根拠・確認方法 | 最小改善案 |
|---|---|---|---|---|
| R01 | 高 | 不正・将来版・別用途のJSONを設定保存で上書きできる。起動時に既定値へ退避した後、Display等の変更による自動保存でも元ファイルを失う | SLM `crates/slm-device/src/config.rs:88–104,157–161`、`crates/slm-desktop/src/app/ui.rs:195–220,296–306`。TRKR `crates/trkr-desktop/src/config.rs:298–319`、IV `crates/iv-desktop/src/ui/settings.rs:503–533`、PLE `crates/ple-desktop/src/main.rs:592–612`、Camera `crates/camera-lab/src/preferences.rs:89–94`は既存内容を検査してから保存。コード経路を確認 | application識別子・既存ファイルの互換性検証、読込失敗後の自動保存停止、安全な別名保存 |
| R02 | 高 | 未保存リストを終了時に確認なく失う。Name変更だけではdirtyにもならず、New List/Open Listの保護が効かない | SLM `app.rs:1430–1437`、`app/ui.rs:1429–1435,1495–1503`。MacデモでNameを変更→New List→確認なしにUntitledへ戻ることを再現 | 名前の変更検知、終了時の保存/破棄/キャンセル。保存キャンセル・保存失敗なら閉じない |
| R03 | 高 | Exportが既存manifestを置換する。同じリストを再Exportすれば同名CSV/PNGも上書き。失敗途中の出力が残り得る | SLM `crates/slm-core/src/experiment.rs:371–419`。Camera `image_export.rs:244–250`は既存画像/sidecarを拒否。TRKR/IVは測定ファイルをcreate_newで予約する設計 | 新規出力ディレクトリを作り既存ファイルを拒否。作業用ディレクトリに書き、全成功後に確定 |
| R04 | 中 | 大量ExportとSave PNG/CSVがUIスレッドで同期実行される。処理中は操作・状態表示更新が止まる | SLM `app.rs:1017–1051`→core exportの逐次render/CSV/PNG。TRKRのsnapshot・IVのfile taskはバックグラウンド処理。コード確認のみで性能時間は未計測 | ワーカー化、進捗・失敗理由・キャンセル・終了待ちを設ける |
| R05 | 中 | 日本語名・日本語パスが読めない | SLM `theme.rs:20–37`はCJK fallbackなし。MacのExperiment Nameに「テスト」を入力すると□3文字になることを実画面で確認。TRKR `precision.rs:559–574`にはWindowsのYu Gothic fallback | WindowsとMacそれぞれに日本語フォントfallbackを追加し、名前/パス/ログを実画面で確認 |
| R06 | 中 | 適用履歴がディスクに残らず、後からTRKR測定時刻とSLMパターンを対応づけられない | SLM `app.rs:397–406`はメモリ内ログのみ。現在のApplied表示は履歴台帳ではない。Shutter `src/journal.rs`は永続JSONL、TRKR/IVは測定記録を保存 | session ID、UTC、item ID、code hash、要求/完了/失敗、表示先、mapping、波長読戻しと検証種別を追記保存 |
| R07 | 中 | Exportのmanifest単体では生成条件と使用版を十分復元できない | `experiment.rs:398–416`のmanifest項目に完全なprofile/spec、アプリ版数がない。Save Listの実験JSONはprofileを保持するため、同じ欠陥として混同しない | Exportに実験JSONを同梱、manifest schemaとアプリ版数・生成条件・出力ハッシュを記録 |
| R08 | 中 | 設定保存のタイミングが混在。Deviceの一部は自動保存、Settings/配色はdirtyだけで保存状態が見えない | `config_dirty`は設定されるが通常UIで参照されない。`app.rs:485–495`、`app/ui.rs`。TRKR/IVにも設定dirty追跡がなく、この部分はシリーズ共通の改善課題 | 自動保存対象と明示保存対象を決め、未保存表示とLoad/終了時の保護を一貫させる |
| R09 | 中 | 通常起動でDemo backendにした場合、最も目立つDEMO表示が出ない | `main.rs:46–50`と`app/ui.rs:2273`はCLIのdemoフラグで判定。SIM/simulatedの補助表示はあるので「表示が一切ない」わけではない。PLEは実際のmodeでバッジ判定 | backendに応じてDEMO・NO HARDWAREを常時表示、履歴にもsimulatedを明記 |

## GUIとシリーズ共通化

| ID | 項目 | 判断・改善候補 |
|---|---|---|
| U01 | バージョン表示 | SLMタイトルは製品名のみ。TRKR/IVと同様に版数を表示し、診断情報と保存物にも含める。`main.rs:46–50` |
| U02 | ファイルダイアログ | 初期フォルダと目的別タイトルを指定し、前回保存先を記憶。`pattern.csv/png`固定よりパターン名・ID由来の既定名が識別しやすい。`app.rs:1043–1047` |
| U03 | 数値の表示幅 | Multi-Wave周期72px・位相60pxに最大10桁を表示するため長い換算値が収まりにくい。`app/ui.rs:1160–1193`、`slm-core/src/units.rs:263–278`。表示精度と内部精度を分離し、必要なら欄を広げる。全値を6桁へ丸めて保存する変更は避ける |
| U04 | 無効入力 | 現状は非有限/パース不能の入力に赤枠だけ。原因と「最後の有効値が使われる」ことを説明。空欄時も整合した表示にする。`layout.rs:355–363` |
| U05 | Default Center | SettingsのCenterは起動時のフォーム初期値。既に開いているフォームへは反映されない。`app.rs:264–269,313–324`。Default centerと明示し、必要なら現在フォームへの適用ボタンを設ける |
| U06 | 一覧のラベル | Add to ListのSingle Wave/Multi-Waveだけでは似た行を区別しにくい。周期・回転など主要条件を表示、詳細tooltipも併用。Sweepの保存ラベルにはtarget_labelがあるが、一覧のpattern_labelは値と単位だけへ省略する（app/ui.rs:1563–1573）。位相30°と回転30°を一覧で区別できない指摘は有効。保存データの欠落とは区別する |
| U07 | キーボード | 一覧にフォーカスした↑↓移動は実装済み。ApplyのCtrl/Cmd+Enter、保存のCtrl/Cmd+Sは、入力中・未接続・処理中のガードを含めて検討。ショートカット表示も必要 |
| U08 | Settingsの取り消し | SLM/PLEは即時反映の非モーダル、TRKR/IVはOK/Cancelのある設定画面。用途差として成立するが、SLMで取り消し可能な下書き編集へ統一すると分かりやすい |
| U09 | 通知 | 保存成功/失敗・接続失敗をログだけでなく操作箇所に短く表示。TRKRのtoastは参考になる。通知を出すだけでログを消さない |
| U10 | パス共通化 | SLMの既定configは既に`~/.kohdalab/slm/config/config.json`で基本規約に沿う。完全に異なる保存場所という評価は不正確。共有AppPathsのAPPLICATIONSにはslmが未登録で、results/logs/runの統一とHOME fallbackが改善点 |
| U11 | 見た目の差 | コンボの背景色、未選択タブの地色、Settingsの配置は差があるが不具合とは限らない。3列寸法・暗色パレットはTRKR系に沿っている。小画面/DPIごとの実画面比較は別途必要 |
| U12 | 設計文書 | カラーマップ3種、Settingsのフローティング化など最新GUIと旧記述のずれを更新 |

## SLM固有で維持すべき点

- Grayscale/Rainbow/Viridisの選択と固定スケール。codeの絶対値を比較する用途では自動スケールへ統一しない。
- 配色と送信コード・CSV数値・フレームhashの分離。他アプリに合わせるために出力RGBへカラーマップを適用してはいけない。
- Patterns常時表示、縦方向のPrevious/Next、複数選択、ドラッグ並替え、Remove All確認は用途に合っている。
- 起動時の画面フィットはシリーズ内でも有用。兄弟アプリの大きな最小幅へ単純に戻さない。
- accesskitはSLMだけの特徴ではなくTRKR/IVも有効。比較レビューの誤記を訂正。

## 実機側で残る確認

- Windowsのロック・ディスプレイ消灯・スリープについて、明示した検知/出力無効化処理がない。`crates/slm-device/src/windows.rs`はdisplay/DPI/setting変更を扱うが、WTS session通知や電源通知の専用処理は見当たらない。実際にロック画面がSLMに出ると断定せず、実機検証と状態遷移の設計が必要。
- desktop readbackは光学応答の確認ではない。GPU出力段の変換、カーソル/overlay、SLM内部LUTまで保証するものではない。
- 最大位相SDK rawは`app.rs:612–617`でログに出るだけで永続記録・2πとの照合がない。SDKで単位を確定し、波長と最大位相の読戻しをセットで記録する。raw値の意味を推測して2πを強制しない。
- 波長SDKが返らない場合、wavelength_busyにより終了要求をキャンセルし続ける経路が残る。UI上に理由と復帰手段が必要。実機でのタイムアウト挙動は未検証。
- 前回修正済みのmapping不一致拒否、表示先に紐づく入力モード確認、非有限位相の拒否、波長書込み開始時の旧記録クリアは、新規未修正問題として再掲しない。

## 再現・確認の記録

1. MacデモをExperimentタブへ切替。
2. Nameへ「テスト」を入力。内部のアクセシビリティ値は「テスト」、画面描画は□3文字。文字コードの破損ではなくフォント表示問題と判断。
3. Name変更後もunsaved表示が出ない。
4. New Listをクリックすると破棄確認なしでUntitledに戻る。
5. 既存ユーザーファイルを使った破壊的な上書き再現は行わず、R01/R03は保存関数と呼出経路を直接確認。
6. 大量Exportの処理時間・最大メモリは未測定。同期処理であることと、件数に比例してrender/書込みする構造は確認。

推奨順序はR01/R02/R03のデータ保護、R04/R05/R06/R07の実験運用、R08/R09とGUI統一、Windows実機検証。小さな見た目の差より保存と記録を先に直す。

## Opus報告から追加した項目と採否

- **R10・中: 終了時Resetの結果が利用者に見えない。** `app.rs:1063–1072`はshutdown結果をstderrへ出すだけ。Windows releaseは`main.rs:1`でコンソールを非表示にする。`worker.rs:678–689`にタイムアウトがあり、通常終了の5秒待ちで確認できない結果も画面には残らない。Dropにも追加の終了試行があるため「必ず5秒で終了」とは断定しない。終了中表示、結果の永続記録、失敗時の明示的な選択が必要。
- **U13・低: Add SweepとAdd to Listで選択の扱いが違う。** Sweepは最初の追加行までスクロールするが選択を変えない（`app.rs:962`）。既存選択を残すか最初の追加行を選ぶかを統一し、選択変更による意図しないauto-applyを避ける。
- **U14・低: Remove SelectedにUndoがない。** 確認を増やすだけでなくUndoを優先候補とする。IVにも確認なしRemoveがあるため、シリーズ規約違反とは扱わない。Remove All確認は既にある。
- **カラーマップの科学的意味。** OpusはPhaseの循環配色とsinφの発散配色を戻す案を提示した。TRKRはRdBu_rで正負を表示している。これは視認性の改善案であり、今回指定された3配色を不具合扱いして固定色へ戻すことはしない。値域と凡例を明記し、将来Phase専用/符号付き専用の表示を追加するか検討する。数値出力の誤りは確認されていない。
- **配布方針の指摘は保留。** OpusはGitHub Actionsと兄弟リポジトリの運用方針の比較を挙げたが、今回GitHubの現在の公開範囲・Actions設定は照会していない。ローカルworkflowの存在だけで違反や不要な課金と断定しない。
- **未知フィールドの往復。** configの未認識項目は型付きデシリアライズで保持されない。将来schemaは拒否しているが、同じschemaの拡張項目をどう扱うかは保存互換性の方針として決める。
- Opusの「入力モード確認も保存せず消える」という一般化は採用しない。確認操作には自動保存呼出があり、未保存Settings/配色とは異なる。

両モデルは設定の上書き保護、未保存変更、日本語フォント、Export、適用履歴を主要課題として一致した。見た目の完全統一や配色固定は必須修正とは扱わない。

## 2026-11-20 優先度順の修正状況

高優先度の保存・データ消失対策を先行し、関連する実験記録と終了処理まで対応した。

| ID | 対応状況 | 実装・確認 |
|---|---|---|
| R01 | 対応 | Configにapplication識別子。保存直前に既存内容を検査し、不正・将来schema・他用途ファイルを保持。失敗時は現在のパスとdirtyを保持 |
| R02 | 対応 | Name変更をdirty化。終了時Save / Discard / Cancel。保存失敗・ダイアログキャンセルでは閉じない。リスト保存先の異種ファイルも保護 |
| R03 | 対応 | 新規Exportフォルダのみ使用。作業用フォルダで全render後、create_newで公開しmanifestを最後に書く。既存出力・途中render失敗・キャンセルをテスト |
| R04 | 一部対応 | Experiment Exportはsnapshotを使うバックグラウンド処理、進捗・キャンセル・終了ガードを追加。単発Save CSV/PNGの非同期化は残る |
| R05 | 実装済・実画面未確認 | Mac/Windows/LinuxのCJK fallbackを追加。Macの日本語glyphテスト成功。Windows実画面・DPI別の表示確認は残る |
| R06 | 対応 | セッション別JSONLにUTC・版数・適用要求/結果/失敗・receipt・profile・波長/最大位相raw・終了結果を保存。simulated区別、書込失敗をGUI表示。ローテーション未実装 |
| R07 | 対応 | manifestにschema/app版数、生成profile、source/spec、日時、code hashを追加。再読込用実験JSONはSave Listで別保存 |
| R08 | 対応 | Config未保存表示とLoad/終了時の破棄保護。既存の自動保存対象は維持 |
| R09 | 対応 | CLIフラグでなく実際のbackendでDEMO表示。履歴にsimulated記録 |
| R10 | 対応 | 非同期終了Reset、失敗/未確認を画面と履歴に表示。失敗後はClose Anywayまで閉じない。正常Resetと失敗のGUI回帰テスト |
| U01/U06 | 一部対応 | タイトルと--versionに版数。Sweep行に対象名を表示。一般波形ラベルの詳細化は残る |

確認: workspace自動テスト88件成功（desktop33 / core31 / notebook2 / device22）、Clippy警告なし。
GUIはeguiのheadlessテストで検証。今回の変更後のMacネイティブ画面、Windows実機、光学応答は未検証。

Exportの最終コピー中にプロセスが強制停止するとmanifestのない不完全フォルダが残り得る。全ディレクトリの原子的renameを保証する方式ではない。
最大位相はSDK rawのまま永続化し、単位が未確認の値を2πと断定・強制していない。

次の順序: 単発CSV/PNG保存の非同期化、波長SDK無応答時の復帰設計、Windowsロック/スリープ時の出力保護と実機試験。その後にSettings取消・Undo・ダイアログ保存先・数値表示幅等の操作改善を進める。

## 2026-11-20 追加対応（残課題の実装）

| 対象 | 対応 |
|---|---|
| 単発CSV/PNG保存 | 保存開始時のsnapshotをバックグラウンド保存。処理中は重複開始と終了を抑止。完了/失敗を通知。単一ファイルの確定処理はキャンセル不可 |
| 波長SDK無応答 | DLL呼出しを同一EXEの専用helperプロセスへ隔離。15秒でkill/reapし、未確認エラーを返す。自動再試行なし。GUI/装置workerの永久待機を避ける |
| Windowsの状態変化 | WTSセッション通知、スリープ/復帰、画面消灯/減光通知を登録。通知後は出力を無効化し、自動復帰しない。通知登録失敗なら接続拒否 |
| U02 | ダイアログに目的別タイトル・セッション内の前回フォルダ。単発保存の既定名はプレビュー対象に由来 |
| U03/U04 | 長い数値は表示のみ短縮、フォーカスで完全な値。NaN/空欄は最後の有効値を保持し、理由をtooltip表示 |
| U05 | Default centerと明示し、Single/Multiフォームへコピーする明示操作を追加（送信なし） |
| U06 | 通常Single/Multi行にも生成条件summaryを表示。Sweep対象名は前回対応済み |
| U07 | Ctrl/Cmd+Enterで選択行適用、Ctrl/Cmd+Sでリスト保存、Ctrl/Cmd+Zで削除Undo。テキスト編集・終了/確認中には装置適用を発火させない |
| U08 | Settingsを下書き編集へ変更。Use Settings / Cancel Settingsはスクロール領域の外側に配置。USB操作と中心コピーは即時操作と明示 |
| U09 | 保存・適用・失敗等の短時間通知を追加。永続ログは保持 |
| U12 | README・設計書・実機チェックリストを更新。配色3種とSettingsの現行構成に整合 |
| U13 | Add Sweepも最初の追加行を選択。選択だけでauto-applyしない |
| U14 | Remove Selected/Allの直近バッチをUndo。後から追加した行は維持。CSV参照も復元し、Undoから実機送信しない |

U10の共有AppPathsパッケージへの統合とU11の見た目の完全統一は、元レビューでも不具合として確定していないため行っていない。既存のconfig/logs規約を維持する。

検証結果:
- 自動テスト95件（desktop39 / core31 / notebook2 / device23）。追加項目は単発保存snapshotと失敗、Undoと後続追加の共存、Settings確定/取消、キーボード入力ガード、数値精度保持、helperのkill/reap。
- Clippy全ターゲット警告なし。デモsmoke17項目成功。
- `windows.rs`は実ファイルを参照するMac上の一時検証crateでwindows-sys APIの型検査成功。これはWindows向けコンパイル/リンクや実機検証とは異なる。
- Windowsターゲットの標準ライブラリ未導入。導入用ダウンロードは名前解決失敗。
- clioneへのSSHは `Operation not permitted` で接続前に拒否。
- Macのネイティブ画面取得はGUIサービスへの接続エラーで完了せず、取得プロセスは中断。新しい画面の目視確認は未完了。

残る確認は、Windows向けビルド/実機、Macネイティブ画面、画面サイズ/DPI別の目視確認。ロック中のOS画面や光学出力そのものをアプリの無効化処理で保証するとは扱わない。

## 2026-11-23 再点検

- 数値欄のフォーカス時とFull value tooltipが10桁相当のformat_numberを使っていたため、f64を往復可能なto_string表示へ変更。コンパクト表示は継続。完全な値が編集欄へ出ることを回帰テストに追加。
- Settingsの未確定下書きがある場合、アプリ終了を保留してUse Settings / Cancel Settingsでの解決を促す。取消後に通常の非同期終了へ進めることをテスト。
- workspaceテスト96件成功（desktop40/core31/notebook2/device23）。
- GitHub APIでwoolen-yarn/kohdalab-slmがpublicであることを確認。ただしmainのapp.rs（blob e6a86e7328d18ea8664ad3d874d578465010a0b9）にはundo_remove、process_export、settings_draftがなく、直近修正は未反映。本ターンでは公開内容を変更していない。
- FableをClaude Code CLIのplanモードで呼び出したが、Not logged inで終了。Computer Use操作ツールも現セッションには見つからず、Fableレビューは未実施。
- ネイティブGUIキャプチャも再試行したがmacOS GUIサービス接続エラーで15秒後に中断。目視確認済みとは扱わない。
