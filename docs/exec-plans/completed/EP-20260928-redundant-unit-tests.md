# EP-20260928 redundant unit tests

## Goal

不要候補のうち、既存の E2E・API 統合テスト等で対象機能と期待挙動を検証できているユニットテストを削除する。

## Scope

- 変更対象は代替を確認したテスト、不要になるテスト専用 import、計画記録のみ。
- アプリ実装、境界値・セキュリティテスト、代替未確認の候補、既存の未追跡ファイルは変更しない。
- 同じ機能名のテストが存在するだけでは代替とせず、実装の呼び出しと assertion を確認する。

## Done

- [x] 削除するテストと既存の上位検証の対応を記録する
- [x] 代替を確認したテストだけ削除する
- [x] 関連検証・差分確認を行い、実測結果を記録する

## Coverage Evidence

| 削除対象 | 維持する上位検証 |
| --- | --- |
| `frontend/src/pages/login/mod.rs` の SSR テスト 1 件 | `scripts/test_frontend_login.mjs` が `#username` に入力しログイン後の画面へ遷移する |
| `backend/src/handlers/attendance.rs` の request 生成テスト 2 件 | `backend/tests/attendance_api.rs` の `test_clock_in_with_specific_date`、`test_clock_out_after_clock_in_succeeds` |
| `backend/src/handlers/admin/requests.rs` の payload 生成テスト 2 件 | `backend/tests/admin_requests_api.rs` の承認・却下 API テストがコメント付き JSON を送信して成功を確認する |
| `backend/src/docs.rs` の空 stub 呼び出しテスト 1 件 | `backend/tests/docs_api.rs` が OpenAPI JSON endpoint の応答・パスを確認する |
| backend の repository mock/constructor/trait テスト 12 件と空 mock テスト 4 件 | `backend/tests/attendance_repository.rs`、`holiday_repository.rs`、`request_repositories.rs` が実 DB で CRUD・承認・却下を確認する。空 mock テストには assertion がない |
| `crates/app/tests/list_active_breaks.rs` の委譲テスト 2 件 | `backend/tests/admin_attendance_api.rs` が空一覧と DB から取得した休憩の各フィールドを確認する |
| `crates/contract/tests/payroll_export_contract.rs` の手組み DTO テスト 1 件 | `backend/tests/payroll_export_api.rs` が CSV BOM と `monthly_not_closed` の応答を確認する |
| `crates/infra-postgres/tests` の trait/lazy pool テスト 6 件 | `backend/tests/attendance_api.rs`、`attendance_correction_api.rs`、`work_schedule_read_api.rs` が実 DB の操作・読み取りを確認する。本番の generic use case 接続が trait 制約を要求する |

合計 31 件。時刻境界、休日の月別絞り込み、画面上の具体的な表示値など、上位検証で代替が確認できない候補は保持する。

## Validation

- `cargo test -p timekeeper-backend -p timekeeper-frontend --lib -- --test-threads=1`: pass（backend 394 件、frontend 379 件）
- `cargo test -p timekeeper-app -p timekeeper-contract -p timekeeper-infra-postgres`: pass
- 上表の API・DB 統合テスト 10 バイナリ: 削除後に再実行して全 85 件 pass
- `FRONTEND_BASE_URL=https://localhost:18443 bash scripts/harness.sh frontend-login`: pass（隔離したローカル環境の既存アプリ image）
- `cargo fmt --all --check`、`bash scripts/harness.sh docs-check`、`bash scripts/harness.sh harness-contract`、`git diff --check`: pass
- `cargo clippy -p timekeeper-backend -p timekeeper-frontend -p timekeeper-app -p timekeeper-contract -p timekeeper-infra-postgres --all-targets -- -D warnings`: 失敗。未変更の `backend/src/handlers/admin/bulk_import.rs:122` と `frontend/src/pages/admin/components/requests.rs:228` に既存の警告がある
- 上記 2 種の既存警告のみ `-A clippy::collapsible_if -A clippy::if_same_then_else` で除外した同じ clippy コマンド: pass
