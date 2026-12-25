# Harness Manual

## Goal

この repo のハーネスは、agent が「何を変えたか」ではなく「どの stage を通したか」で完了を判断するための実行面です。
入口は `scripts/harness.sh` に統一します。

## Principles

- 1 つの共通入口を使う
- 変更 seam に近い最小 stage から始め、残るリスクに応じて検証を広げる
- 主要な利用者フローは browser E2E の green を最終受け入れとし、計算・認可・DB 不変条件には必要な統合・ユニットテストを残す
- live 環境前提の検証と local test を分ける
- issue / PR には stage 名と結果を書く

## Stages

### `doctor`

ローカル前提の確認です。

- `bash`
- `cargo`
- `node`
- `python3` 3.8 以上
- `curl`

また、live smoke を回す場合に使う URL も表示します。

### `docs-check`

ハーネスと再構築 architecture の source of truth が揃っているかを確認します。

確認内容:

- root `AGENTS.md`
- `docs/manual/CODING_AGENT.md`
- `docs/manual/HARNESS.md`
- `docs/design-docs/harness-engineering.md`
- `docs/design-docs/rebuild-architecture.md`
- `docs/exec-plans/completed/EP-20260610-rebuild-architecture-harness.md`
- `.agent/PLANS.md`
- 安定ハーネス文書に旧 VCS 前提が残っていないこと

```bash
bash scripts/harness.sh docs-check
```

`docs-check` は最後に `harness-contract` も実行します。

### `harness-contract`

実行可能な stage とハーネス文書が同期していること、および `AGENTS.md` と
`.agent/PLANS.md` のローカル Markdown リンクがリポジトリ内の実在する対象を指すことを
確認します。

```bash
bash scripts/harness.sh harness-contract
```

### `fmt-check`

```bash
cargo fmt --all --check
```

### `backend-unit`

```bash
cargo test -p timekeeper-backend --lib
```

### `domain-proofs`

```bash
cargo test -p timekeeper-domain
cargo kani -p timekeeper-domain -j 4 --output-format terse
```

`crates/domain` のテストと、[Kani](https://model-checking.github.io/kani/) による勤怠区分・休暇台帳・勤務予定・保存期間・36 協定・休憩と休息の証明を実行します。`crates/domain` を変更したら実行してください。証明は 4 並列で約 6 分半かかります。

証明とテストは確認する範囲が違うため、両方を通します。

- 証明（`#[cfg(kani)]` の `proofs.rs`）: 次の計算を、範囲内の全入力で確認する
  - 勤怠区分: 休憩の控除、深夜分、日次・週次の区分、法定休日労働の範囲、flex 清算、日種別が無い法定休日の検出。法定休日労働は 0 時での分割と日次の通算を別々に証明し、翌日の日種別とのつながりは具体例のテストで確認する。休憩は 3 件まで、勤務は翌日末までに限る
  - 休暇台帳: 1 イベントの記帳、時効、失効の補記、FIFO 引当、付与ルールの選択、基準日、時効日、取得義務の期間・取得分・状態。記帳は件数を限らず、時効の月数は 60 か月まで、取得分は 2 イベント、引当の算術は 3 ロット、残高からの引当は 1 ロット、補記は 2 ロット、付与ルールは 3 行、基準日は 3 回目まで、日付は 2000〜2100 年に限る
  - 勤務予定: 勤務と休憩の妥当性、所定分、flex の契約分、コアタイムの範囲、週をまたぐ重なり。休憩は 2 件、コアタイムの範囲は 1 件までに限る
  - 保存期間: 起算日、満了日、法定の最低年数、削除を止める条件。日付は 2000〜2100 年、年数は 100 年までに限る。規則との対応は [data-retention.md](../design-docs/data-retention.md) の `RET-*` に示す
  - 36 協定: 2〜6 か月平均の最大、上限と警告の判定、年度の初日。1 か月は 31 日分の分数までに限る
  - 休憩と休息: 労働時間に対する休憩の不足（労基法 34 条）、勤務間の休息の不足。勤務は 2 日分、休息は 4 日以内に限る
- テスト（`crates/domain/tests/`）: 日時から整数への変換、並べ替え、台帳イベントのロットへの振り分け、複数日の受け渡しなど、証明が扱わない部分を具体例で確認する

Kani が無い環境では skip せず fail します。初回だけ次を実行してください。

```bash
cargo install --locked kani-verifier --version 0.69.0
cargo kani setup
```

### `backend-integration`

```bash
cargo test -p timekeeper-backend --tests --no-fail-fast
```

内部では `scripts/harness.sh` が `BACKEND_INTEGRATION_LOCK`（既定: `target/harness-locks/backend-integration.lock`）を `flock` で取得してから実行します。理由は "Suite Execution Model" を参照してください。`--no-fail-fast` を付けているのは、この stage が ~50 の独立した test binary を束ねているため、1 binary の failure で以降の binary が丸ごとスキップされると harness の signal が失われるためです（1 binary の failure でも stage 全体としては exit code が非 0 になります）。

### `backend-security-smoke`

```bash
bash scripts/harness.sh backend-security-smoke
```

auth / lockout / rate-limit / password / mfa / session まわりの focused integration test だけを実行します（`scripts/harness.sh` の `BACKEND_SECURITY_SMOKE_TESTS` 参照: `auth_flow_api`, `auth_lockout_redis_integration`, `rate_limit_redis_integration`, `password_api`, `password_reset_api`, `mfa_api`, `session_api`, `active_session_repo`）。`backend-integration` full suite より短時間で認証/セキュリティ系の regression を検知したい場合に使います。`backend-integration` と同じ `BACKEND_INTEGRATION_LOCK` を使うため、両者を同時に走らせても cross-invocation の DB 競合は起きません。

### `worker-once`

```bash
DATABASE_URL=postgres://... REDIS_URL=redis://... JWT_SECRET=... \
  bash scripts/harness.sh worker-once
```

`lockout_notification_worker` バイナリ（`backend/src/bin/lockout_notification_worker.rs`）を
`--once` フラグ付きで 1 回だけ起動する smoke stage です（tech-debt-tracker.md item #7
「Queue / Worker Operational Debt」Recommended Fix 3）。他の smoke stage（`api-smoke` /
`frontend-login`）と違い、HTTP 経由ではなく worker が直接 Postgres / Redis へ接続するため、
testcontainers の代わりに **live な** `DATABASE_URL` / `REDIS_URL` / `JWT_SECRET`
（`Config::load()` が要求する 32 文字以上の secret）が事前に必要です。未設定の場合は
`require_env` が該当する環境変数名を添えて即座に fail します。

`--once` は「起動時に due な retry を 1 バッチだけ queue へ戻し、queue から 1 件だけ job を
処理し（何もなければ何もしない）、その後ループせず終了する」という drain 境界を持ちます
（通常運用のループモードとの違いは [RUNBOOK.md](./RUNBOOK.md) の
"Notification Worker Operations" を参照）。queue が空でも `Ok(None)` を返して正常終了するため、
このステージは「新しい lockout イベントが飼っているかどうか」ではなく「worker バイナリが
設定済みの Postgres / Redis に対して実際に起動・終了できるか」を検証するものです。

### `clippy-backend`

```bash
cargo clippy -p timekeeper-backend --all-targets -- -D warnings
```

repo を移動した後に `utoipa-swagger-ui` の path エラーで失敗する場合は、`cargo clean -p utoipa-swagger-ui` を 1 回実行してください。毎回実行すると backend と全 test binary が再ビルドになるため、stage には含めません。

### `clippy-frontend`

```bash
cargo clippy -p timekeeper-frontend --all-targets -- -D warnings
```

### `api-smoke`

```bash
BACKEND_BASE_URL=http://localhost:3000 bash scripts/harness.sh api-smoke
```

内部では先に `GET /api/config/timezone` で live backend の疎通を確認し、その後 [scripts/test_backend.sh](../../scripts/test_backend.sh) を実行します。`/health` や `/api/health` は前提にしません。

### `frontend-login`

```bash
FRONTEND_BASE_URL=https://localhost:8080 bash scripts/harness.sh frontend-login
```

内部では [scripts/test_frontend_login.mjs](../../scripts/test_frontend_login.mjs) を使い、未認証時の保護ルート、ログイン後のダッシュボード・勤怠・申請画面、ログアウト後の保護ルートを確認します。データ作成を伴わないため繰り返し実行できます。管理者アカウントは `E2E_ADMIN_USER` / `E2E_ADMIN_PASS` で指定できます（既定: ローカル seed の `admin` / `admin123`）。

## Suite Execution Model

`backend/tests/*.rs` の integration test は 1 ファイル = 1 バイナリで compile されます。この節は
「どこまでが安全に並列で、どこからが手動で気をつけるべきか」を実測ベースで明文化します
（tech-debt-tracker.md item #5「Test Harness Fragility」参照）。

- **同一 `cargo test` invocation 内は逐次実行**: `cargo test -p timekeeper-backend --tests`
  （または `--test A --test B` のように複数 test target を指定した単一呼び出し）は、各 test
  binary を **1 つずつ順番に** 実行します。2 本の probe test binary（それぞれ 3 秒 sleep）で
  実測したところ、2 本目は 1 本目が完全に終了してから開始しており、重なりはありませんでした。
  したがって、単一の `bash scripts/harness.sh backend-integration` 実行の中では、file-local /
  `support::integration_guard()` による同一バイナリ内シリアライズで十分であり、ファイルをまた
  いだ `TRUNCATE` 競合は原理的に発生しません。
- **バイナリ内の並列は `#[tokio::test]` 単位**: 同じファイル内の複数 `#[tokio::test]` は既定で
  並列実行されるため、`support::integration_guard()` によるファイル内シリアライズは引き続き必
  要です。
- **実際のリスクはクロス invocation**: `support/mod.rs` の `#[ctor]` は `TEST_DATABASE_URL` が
  未設定なら test binary ごとに使い捨ての testcontainers Postgres を起動するため、既定では
  binary 間で DB を共有しません。一方、`scripts/test_backend_integrated.sh` は
  `docker-compose.test-db.yml`（`127.0.0.1:55432` の固定 Postgres）を `TEST_DATABASE_URL` として
  全 test binary に共有させる高速経路です。この経路を使っている状態で、**別々の端末やエージェ
  ントセッションが同時に** `cargo test` / `scripts/harness.sh backend-integration` /
  `backend-security-smoke` を実行すると、file-local な in-process mutex ではプロセスをまたいだ
  競合を防げません。
- **対策**: `scripts/harness.sh` の `backend-integration` と `backend-security-smoke` は、実行前
  に `BACKEND_INTEGRATION_LOCK`（既定 `target/harness-locks/backend-integration.lock`）を
  `flock` で取得します。これにより、同じ共有 DB を指す複数の harness 呼び出しが同時に走っても
  自動的に直列化されます。`flock` が存在しない環境ではロックなしで実行され、その旨をログに出し
  ます。
- **運用ルール**: 共有 DB 経路（`scripts/test_backend_integrated.sh` や `TEST_DATABASE_URL` を
  手動 export する運用）を使うときは、`scripts/harness.sh` 経由で実行することを推奨します。直接
  `cargo test` を叩く場合は、同じ共有 DB に対して複数の invocation を同時に走らせないでくださ
  い。使い捨て testcontainers 経路（`TEST_DATABASE_URL` 未設定）であれば、この制約はありません。

## Profiles

### `lint`

repo-wide の formatting / lint gate です。

1. `docs-check`
2. `fmt-check`
3. `clippy-backend`
4. `clippy-frontend`
5. `cargo clippy --all-targets -- -D warnings`

### `smoke`

主要な読み取りフローを含む最小限の end-to-end 確認です。

1. `doctor`
2. `backend-unit`
3. `api-smoke`
4. `frontend-login`

### `full`

repo の主要入口を一通り確認します。

1. `doctor`
2. `lint`
3. `backend-unit`
4. `domain-proofs`
5. `backend-integration`
6. `api-smoke`
7. `frontend-login`

## Typical Flows

### Backend bug fix

```bash
bash scripts/harness.sh doctor
bash scripts/harness.sh fmt-check
bash scripts/harness.sh backend-unit
```

影響する利用者フローの E2E と、必要な統合テストを追加します:

```bash
bash scripts/harness.sh backend-integration
bash scripts/harness.sh frontend-login
```

### 勤怠区分など domain の変更

```bash
bash scripts/harness.sh fmt-check
bash scripts/harness.sh domain-proofs
```

### Auth / routing / cookie / refresh 変更

```bash
bash scripts/harness.sh doctor
bash scripts/harness.sh lint
bash scripts/harness.sh backend-unit
bash scripts/harness.sh api-smoke
bash scripts/harness.sh frontend-login
```

### PR 前の確認

```bash
bash scripts/harness.sh full
```

### Docs / harness / architecture 変更

```bash
bash scripts/harness.sh docs-check
git diff --check
```

## Reporting Format

PR / issue / final response では、次の 3 点だけを残します。

- 実行した stage
- pass / fail
- fail の場合は「今回差分」か「既存問題」か

例:

```text
- `doctor`: pass
- `docs-check`: pass
- `fmt-check`: pass
- `backend-unit`: pass
- `backend-integration`: not run
- `clippy-backend`: pass
- `clippy-frontend`: pass
- `lint`: pass
```
