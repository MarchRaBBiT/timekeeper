# リポジトリ ガイドライン

**Updated:** 2026-09-24
**Project:** Timekeeper - 勤怠管理システム

## Purpose

この `AGENTS.md` は repo のハーネス入口です。
長い実装方針や運用手順を 1 ファイルに詰め込まず、以下の 3 つだけを先に決めます。

1. どこを source of truth にするか
2. どの順で検証を積み上げるか
3. 完了を何で判定するか

詳細な運用は次を参照します。

- コーディングエージェント共通規約: [docs/manual/CODING_AGENT.md](./docs/manual/CODING_AGENT.md)
- ハーネス利用手順: [docs/manual/HARNESS.md](./docs/manual/HARNESS.md)
- ハーネス設計意図: [docs/design-docs/harness-engineering.md](./docs/design-docs/harness-engineering.md)
- 1から作り直す場合の再構築方針: [docs/design-docs/rebuild-architecture.md](./docs/design-docs/rebuild-architecture.md)
- 複雑タスク計画: [.agent/PLANS.md](./.agent/PLANS.md)

## Source Of Truth

- ハーネス入口と完了判定: この `AGENTS.md`
- Codex のプロジェクト既定モデル: `.codex/config.toml`
- コーディングエージェント共通規約: `docs/manual/CODING_AGENT.md`
- 長時間・複数レイヤー作業の進捗: `ExecPlan`
- 実行可能な検証入口: `scripts/harness.sh`
- 現行 backend API 契約一覧: `docs/design-docs/backend-api-catalog.md`
- 再構築 target architecture: `docs/design-docs/rebuild-architecture.md`
- 再構築 implementation plan: `docs/exec-plans/completed/EP-20260610-rebuild-architecture-harness.md`
- 各レイヤーの詳細規約:
  - [backend/AGENTS.md](./backend/AGENTS.md)
  - [frontend/AGENTS.md](./frontend/AGENTS.md)
  - [backend/tests/AGENTS.md](./backend/tests/AGENTS.md)

## Architecture Direction

通常の bug fix / feature work は現行構成を尊重します。
ただし、`1から作り直す`, `再設計`, `rebuild`, `architecture reset`, `harness 再構築` のような作業では、次の方針を優先します。

- Rust modular monolith を基本形にする
- PostgreSQL 専用にする。SQLite 互換を新しい前提にしない
- browser 認証は opaque server-side session + HttpOnly Secure cookie を第一候補にする
- JWT は外部 API / service token 用に限定する
- Redis / read replica / queue は初期必須ではなく、運用上の根拠が出た段階で追加する
- API DTO / OpenAPI / frontend client は contract 境界で同期する
- 巨大 handler / global API client / 巨大 view_model を増やさず、use case と feature 境界へ分解する

## Harness Loop

変更する箇所とリスクに応じて進めます。

1. この入口を確認し、変更対象に関係する規約とコードを読む。再構築作業では `docs/design-docs/rebuild-architecture.md` も確認する
2. 複数レイヤーや長時間の作業では `ExecPlan` を作る。小さな修正では省く
3. 機能追加・bug fix は利用者の期待挙動を示す test を先に用意して失敗を確認し、その後に実装する。今回は既存機能への E2E 後付けを例外とする
4. 変更 seam に近い harness stage から検証し、影響する主要フローの E2E を最終的な受け入れ判定に使う。文書や設定だけの変更は対応する契約検証を使う
5. 差分を確認して `git commit` し、関連 issue / PR / plan があれば実測結果を記録する

## GPT-6 Codex

- プロジェクト既定は `gpt-6-sol` / `medium`。利用者がモデルや推論強度を指定した場合は、その指定を優先する
- 明示された変更範囲と安全上の境界を守り、通常の実装判断は自律的に進める。追加の判断が必要な場合も、先に確認可能な成果物まで進める
- 完了条件と検証規模は変更の影響で決める。小さな文書修正に広範な Rust test を要求せず、挙動・セキュリティ・データ整合性の変更には必要な検証を省かない
- 独立した調査やレビューは並列化できる場合に委任し、同じファイルへの同時編集は避ける

## Validation Ladder

重い検証を最初から回さず、下から順に積み上げます。

1. `doctor`
   - 必須コマンド、依存ツール、live URL 前提を確認
2. `docs-check`
   - ハーネスと再構築 source of truth の存在・整合を確認
3. `harness-contract`
   - 実行可能な stage と文書の同期、および harness / ExecPlan のローカルリンクを確認
4. `fmt-check`
   - `cargo fmt --all --check`
5. `backend-unit`
   - `cargo test -p timekeeper-backend --lib`
6. `domain-proofs`
   - `cargo test -p timekeeper-domain` と Kani による勤怠区分・休暇台帳・勤務予定・保存期間・36 協定・休憩と休息の証明（Kani の導入が必要。詳細: [docs/manual/HARNESS.md](./docs/manual/HARNESS.md)）
7. `backend-integration`
   - `cargo test -p timekeeper-backend --tests`
8. `backend-security-smoke`
   - auth / lockout / rate-limit / password / mfa / session の focused `cargo test`（詳細: [docs/manual/HARNESS.md](./docs/manual/HARNESS.md)）
9. `worker-once`
   - `lockout_notification_worker --once` を live Postgres/Redis に対して 1 回実行する運用 smoke（詳細: [docs/manual/HARNESS.md](./docs/manual/HARNESS.md)、[docs/manual/RUNBOOK.md](./docs/manual/RUNBOOK.md)）
10. `clippy-backend`
   - `cargo clippy -p timekeeper-backend --all-targets -- -D warnings`
11. `clippy-frontend`
   - `cargo clippy -p timekeeper-frontend --all-targets -- -D warnings`
12. `lint`
   - `docs-check + harness-contract + fmt-check + clippy-backend + clippy-frontend`
13. `api-smoke`
   - live backend に対する API スモーク
14. `frontend-login`
   - live frontend に対する Playwright E2E（未認証ガード、ログイン、勤怠・申請画面、ログアウト）
15. `smoke`
   - doctor / backend unit / live API / frontend E2E を束ねた最小検証
16. `full`
   - 上記を束ねた統合実行

共通入口:

```bash
bash scripts/harness.sh --list
bash scripts/harness.sh doctor
bash scripts/harness.sh docs-check
bash scripts/harness.sh harness-contract
bash scripts/harness.sh fmt-check
bash scripts/harness.sh backend-unit
bash scripts/harness.sh domain-proofs
bash scripts/harness.sh backend-security-smoke
bash scripts/harness.sh worker-once
bash scripts/harness.sh lint
bash scripts/harness.sh smoke
bash scripts/harness.sh full
```

## Completion Rule

該当する条件を満たしたときに完了とみなします。実行できない検証は理由を報告します。

- 主要な利用者フローの変更には期待挙動を示す E2E があり、最終的に green。E2E だけでは確認しにくい計算、認可、DB 不変条件は必要な統合・ユニットテストでも確認する
- 変更 seam に対応する harness stage が green
- docs / harness / architecture 変更では `docs-check` と `harness-contract` が green
- Rust コード変更では `cargo fmt --all --check` と関連する clippy stage が通る
- 関連 issue / PR / ExecPlan があれば実測結果が残っている
- 対応する `git` commit が作成されている

## Command Quick Reference

```bash
# ハーネス入口
bash scripts/harness.sh --list
bash scripts/harness.sh lint

# backend
cd backend && cargo run

# frontend
pwsh -File .\\scripts\\frontend.ps1 start

# focused backend integration
./scripts/test_backend_integrated.sh

# live API smoke
./scripts/test_backend.sh
```
