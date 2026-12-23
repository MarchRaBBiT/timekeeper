# EP-20260925 E2E acceptance policy

## Goal

既存の主要なブラウザ経路へ後付けの E2E を追加し、今後の機能変更ではテスト先行・最終 green を完了条件にする。

## Scope

今回の E2E は、隔離したブラウザで未認証ガード、ログイン、勤怠・申請画面、ログアウトを確認する。永続データを作る既存の手動 E2E は、隔離 DB と後片付けが整うまで常時 gate に含めない。既存機能の振る舞いは変更しない。

## Done

- [x] 方針と harness の説明を E2E 受け入れ、補助的な統合・ユニットテスト、テスト先行に揃える
- [x] 既存機能のブラウザ E2E を拡充し、失敗時に非 0 で終了する
- [x] `docs-check`、`harness-contract` とブラウザ E2E の実測結果を記録する

## Validation

- `node --check scripts/test_frontend_login.mjs`: pass
- `bash scripts/harness.sh docs-check`: pass
- `bash scripts/harness.sh harness-contract`: pass
- `bash scripts/tests/harness_contract_test.sh`: pass
- `FRONTEND_BASE_URL=https://localhost:18443 bash scripts/harness.sh frontend-login`: pass（隔離したローカル Podman 環境の既存アプリ image を使用）
- `git diff --check`: pass

この共通 E2E は未認証ガード、ログイン、ダッシュボード・勤怠・申請画面の読み取り、ログアウトを対象とする。打刻や申請・承認などの更新フローは今回の gate に含まれず、該当機能を変更するときに専用 E2E を追加する。
