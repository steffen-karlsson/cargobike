# cargobike-server

_The centralized release server: REST API, auth, webhooks (Phase 5), durable execution._

## Purpose

`cargobike-server` is the server binary (lib + thin `main`): it owns the HTTP
surface (axum), the PostgreSQL state, the auth stack, and the process
bootstrap. It coordinates releases; it never builds or deploys anything
(PRD §1). Its deps include `cargobike-core` today; the durable engine
(`cargobike-engine`) and the GitHub provider wiring are the top audit item
([`docs/TODO-phase-audit.md`](../../docs/TODO-phase-audit.md) §0).

Components:

| Module | Contents |
|---|---|
| `config` (§4.17, §13) | The YAML config's LOADER: top-level section types re-exported from `cargobike-core::config` (the value types moved there so the CLI's offline `validate` parses the same file, 4.8/US-13), secret-shaped values (`{ file }` / `{ env }` / `{ secret }`, literals warned), post-parse `${VAR}` / `${VAR:-default}` interpolation that refuses inside secret fields, curated `CARGOBIKE_SERVER_*` overrides, secret materialisation, GitHub-provider env stamps, the registry RESOLUTION (§4.13a: the raw applications — `extends` overrides included — become the resolved registry; an unknown group or a missing `source`/`template` on an explicit app refuses the load) |
| `discovery` (§4.13a) | The application-group scan: the boot scan materialises the deployment repository's matching files into virtual applications (`list_tree` → the shared match/discover/materialise in `cargobike-core::groups`), the registry REBUILDS from the resolved explicit applications each pass (a deleted deployment file removes the app), the `extends` override wins with its pinned source (logged), a same-name collision without `extends` skips the discovered entry with the error logged — never a silent override — and the periodic task rescans each group on its own `interval` with an immediate rescan on every config change (a SIGHUP reload triggers it). Best-effort by design: an unavailable deployment repo logs and the current registry stands; the skips carry reasons |
| `validation` (2.7) | Boot validation's I/O halves: the `templates.directory` loader and the wrapper over the PURE rules in `cargobike-core::validation` (shared with the CLI's offline `validate`, 4.8/US-13) plus the boot-exact argon2 parse of every API-key hash (the shared rule is a structural PHC shape — never stricter than the boot check) — and the shared rules now include the offline `inputs.<name>` reference check and `VersionScheme::of` (the registry versioning block mapping, moved to core for the CLI's validate) |
| `auth` (2.5/2.6) | Claim matching (glob by default, AND, array-or —), algorithm allowlist, OIDC verification (discovery document → `jwks_uri`, cached per issuer with the legacy direct path as fallback — the GitHub Actions issuer's `/.well-known/jwks` resolves without a `jwks_url` override; unknown-`kid` refetch rate-limited to one per 30s per URL), the CI context + actor + `sha` claim built from VERIFIED claims only (F-83/F-84/F-95: the Actions provider label keys on the real issuer, the run URL synthesised from the verified repository+run id), argon2 API keys with rotation + expiry, the localhost-only bootstrap key, `authorize_create` (grant + `releasers` + `repository_id`; F-93: an org-wide group source matches the token's `repository_owner_id` — any repository in the org can release, a foreign org refuses), the Bearer middleware |
| `http` (2.1/2.4/2.8) | Router with RFC 9457 problem details (`http::errors` serialising `cargobike_api::ProblemDetails` — the vocabulary and the shape's ONE home, §16 rule 12; the constants re-exported so the routes read locally), health surfaces (`live`/`ready`/`startup`), `clientconfig` (issuer+audience hints only), release endpoints (list with filters + cursor pagination, idempotent create with 202/200 — the `(application, version)` dedupe among non-terminal rows plus the caller's `Idempotency-Key` header converging retries on the first attempt's release; the body is the api crate's `CreateReleaseRequest` (§16 rule 12 — the parse and its canonical refusals live with the shape; the CLI serialises the same DTO), the flat `annotations` string map landing verbatim in `metadata.annotations` (F-84's untrusted half; a structured value refuses 400 naming the annotation); the create/cancel seams append the release's first/last events, actor = the caller, into the hash-chained log —, get, cancel with If-Match guard, retry: the failed release forks in place at the same ID with `fork_from` appended, `--new` copies to a fresh row carrying `retried_from`, terminal-only delete, `GET …/{id}/events` (F-105/F-116: the immutable log cursor-paged by the per-release sequence, every item carrying `hash`/`prev` so a reader re-verifies F-113's chain), `GET …/{id}/watch` (F-102: SSE over the same table — `Last-Event-ID` resumes, each frame's `id:` is the sequence, `event:` the kind, the stream closes once the release is terminal), `GET …/{id}/snapshot` (F-105: the pinned snapshot persisted at create — migration `0008` — served verbatim under `release:read`; the purity rule makes the pinned one the honest answer, not a re-provision; it follows the row out on delete while F-114's event log stays)), `whoami`, `GET /api/v1/applications` (F-106: the registered applications with their F-10 availability), trace/panic/body-limit/sensitive-header middleware; the election split (F-131): `boot` elects BEFORE the executor launches — a leader activates its engine, a standby serves `ready` 503 and mutations answer the standby problem (reads still serve; the `require_leader` gate sits outside auth so an unready replica answers 503 before credentials), and a later `Lost` verdict stops the executor and exits the process; plus the webhook lane (5.1): `POST /webhooks/{provider}` verifies before any parse (the shared HMAC normalise), deduplicates on the delivery id, fast-acks 202 (200 acknowledge-ignored on unrecognised events), enforces the provider allowlist (F-49/F-51: the pinned `auth.installation_id` and the `repositories.allow/deny` globs over the delivery's repository path — deny-by-default, deny wins, out-of-list deliveries acknowledge 202-and-are-ignored with the reason logged), under its own body-limit lane |
| `availability` (F-10) | Verified-path labels: the registry's declared `source.path` checked against the provider (`get_repo_path` over a path-less probe — the provider's truth, never the label echoed back). Mismatch, provider error, or unknown provider = the application is *unavailable* (fail-closed): the create refuses 409 naming the reason, `GET /api/v1/applications` surfaces it, and the background sweep (`reconciler.verified_path_interval`, default 1m) re-verifies against the CURRENT config so a renamed-back repo or a healed outage converges without a restart. Apps without a declared path have nothing to verify; the strict fail-on-error check belongs to `cargobike validate --resolve` (4.8) |
| `db` (2.3) | Pool + migrations: `releases`, events, leases, CR correlation, create-idempotency-key tables, the releases' pinned `snapshot` column (F-105, migration `0008`) |
| `release` (2.3/2.4) | `ReleaseRepository`: JSONB documents + column indexes, the pinned `snapshot` JSONB riding the row (F-105), idempotent create over `(application, version)` among non-terminal rows, phase/terminal updates with optimistic concurrency (`If-Match`/`resource_version`), terminal-only delete (event log retained); the create's provision stages per-environment inputs (repo, edits, commit message, custom inputs, the registry-only `require_branch_protection` flag the `change-request` step's F-65 fail-closed gate reads, and the registry's R11 `change_request` overrides), enforces F-32a (every environment must supply every declared per-environment input — nulls count as missing — with a 400 naming the gap), resolves the F-147 format-string placeholders at provision time (`commit_message` and `change_request.{title,body}`: `{application}`/`{environment}`/`{version}`/`{release_id}`/`{release_url}` + `{{`/`}}` escapes), refuses paused applications/environments with 409 `StateConflict` naming the reason (F-142), refuses unavailable applications the same way (F-10: a verified-path mismatch or an unverifiable label; the idempotency-key replay still answers), stamps the caller's verified identity (`status.actor` + `status.ci`, F-83/F-84; the webhook path records the verified sender, F-97), and verifies the version against the provider's tag object when `require_tag` + `tag_format` demand it (F-95: the tag must exist, and the provenance SHA — the OIDC token's verified `sha` claim, the webhook payload's SHA, or an API-key request's SHA — must match the tag's commit; providers without `tag_lookup` fail closed) |
| `engine` | The engine's hosting: the services from the config (the providers' build incl. the GHES `api_url` and F-122's per-repo shape (an omitted `auth.installation_id` resolves each repository's own installation and mints repository-scoped tokens; a pinned id keeps today's static client), the named secrets' credential store, the egress-guarded HTTP seam (F-117's full SSRF set: built-in deny ranges never removable, deny extends, allow excepts; every resolved address checked, one refused record refuses the name; the connect pinned to the checked addresses — the rebinding defence; every redirect hop re-checked, limit 5; env proxies never consulted, the config's explicit proxy the only one), the leases/status/correlation stores), the DBOS boot with the interpreter (v2; the legacy v1 name registered for the drain) + cleanup + webhook + retry + reconciler registered before `launch()`; the engine knobs wire from the config (the step-output cap, the CEL's length bound), the materialised per-provider webhook secrets, the tag-push creator (the registry scan + `tag_format` extraction + the F-82 fail-closed tag-protection check + the shared create core), the production signal seam over the releases join, and the reconcile loop's start — F-131 splits hosting from running: `host()` builds everything UN-launched and `activate()` (the leader's alone, latched once) runs `launch()` and starts the reconciler; the standby's webhook lane `StandbyEnqueue` lazily connects a `dbos::Client` (app name `cargobike`, the SAME schema the leader's executor polls) and enqueues `cargobike.webhook.v1` onto the internal queue with the deterministic id `cargobike/webhook/<provider>/<delivery>` |
| `leader` | The leader-election fence (F-131): `pg_try_advisory_lock` on ONE dedicated held-for-life connection (never a pooled one — pool recycling silently drops the session and the lock; the URL is `leader_election.database_url`, defaulting to `database.url`, and must bypass PgBouncer transaction pooling per F-136), a ping watchdog that reports `Lost` the moment the connection dies (the boot's fence: stop the executor, exit the process — two active executors are the one unrecoverable state), and a standby retry loop that promotes when the dead leader's session releases the lock. The guard's `backend_pid()` is the tests' terminate target — `pg_terminate_backend` on it is a real lock loss. Tests elect on isolated lock ids (`spawn_with`) so parallel suites sharing the fixture database never contend on the production id. Unit tests: contention + real-loss fence + promotion, and the disabled (single-replica) immediate win; two E2E binaries cover the boot's split (see `http`) — the standby surfaces with the webhook enqueue, and a child-process leader fenced by a real `pg_terminate_backend` with the standby promoting |
| `main` | clap args (`--config`, `--listen`, `--public-url`; `CARGOBIKE_SERVER_CONFIG` env), `hash-api-key` stdin subcommand (§9.3), logging init |

## Status

The server runs the durable engine end to end: the boot registers the
interpreter/cleanup/reconciler before `launch()`, the create provisions a
snapshot and starts the interpreter (the release status advances live via
the engine's status store), and the cancel stops the workflow and starts
the cleanup that closes recorded CRs, deletes branches and settles the
leases. The approvals endpoint (Phase 5.5, F-59/F-96) records
decisions per principal per step of the current attempt (migration
`0007`), runs the approvers policy, and starts the engine's
`cargobike.approval.v1` workflow once the threshold crosses (or
immediately on a reject). Application-group discovery (§4.13a) runs
the boot scan + the periodic rescan over `list_tree` (F-93's
org-wide `owner_id` authorization included). Restart recovery is E2E-tested
(`tests/restart_recovery.rs`): a release parked at its merge wait
survives the executor's death — a fresh boot over the same deployment
schema recovers the pending workflow (steps replay, nothing re-acts),
re-parks at the durable recv, and the merge event delivered to the new
boot completes it. Leader election (F-131/F-136, default ON) runs
the full fence: the boot elects before launching the executor, the
standby serves reads + webhook enqueues only, a lock loss stops the
executor and exits the process, and the standby promotes on its next
retry (the E2E proves the whole chain with a real
`pg_terminate_backend`). The snapshot endpoint
(F-105) serves the release's PINNED snapshot — the create-time
provision persisted with the row (migration `0008`), served verbatim
(the interpreter's purity rule makes the pinned one the honest
answer, not a re-provision against a moved registry); it follows the
row out on delete while F-114's event log stays. The supersede
chain's server side is E2E-tested end to end
(`tests/supersede_e2e.rs`): the registry's per-environment
`concurrency` overrides the template's default on the compiled
snapshot (the provision's precedence half, R11), the
higher-versioned POST takes the lease over — the old release reads
`Superseded`, its CR closed by the cleanup, the event log records
the hand-over with the F-113 chain — and F-72's guard REJECTS a
lower version with `ConcurrencyRejected` while the holder runs.
The full SSRF set landed with F-117.

## Usage

```bash
# Development bootstrap without a config file (§13.2).
CARGOBIKE_SERVER_DATABASE_URL_FILE=/run/secrets/db-url \
CARGOBIKE_SERVER_GITHUB_APP_ID=123 \
CARGOBIKE_SERVER_GITHUB_PRIVATE_KEY_FILE=/etc/cargobike/key.pem \
CARGOBIKE_SERVER_BOOTSTRAP_API_KEY_FILE=/etc/cargobike/bootstrap-key \
cargobike-server
```

With a config file (`/etc/cargobike/config.yaml` by default; flag or env
override):

```bash
cargobike-server --config /etc/cargobike/config.yaml
```

Produce a hash for `auth.api_keys[].hash`:

```bash
printf 'the-plaintext-key' | cargobike-server hash-api-key
```

The SIGHUP reload re-reads config, re-validates, and swaps the shared
config the auth layer and handlers read; a broken file logs and keeps the
previous one.

### Curated overrides (F-125)

Every scalar has three sources — flag > env > config file > default —
over a **published** list (never an automatic `__` mapping: lists such as
`applications` cannot be env vars, and an automatic mapping would freeze
every internal key name into a stable API).

| Surface | Name | Maps to |
|---|---|---|
| flag | `--config` (env `CARGOBIKE_SERVER_CONFIG`) | the config file path (default `/etc/cargobike/config.yaml`) |
| flag | `--listen` | `server.listen` |
| flag | `--public-url` | `server.public_url` |
| env | `CARGOBIKE_SERVER_LISTEN` | `server.listen` |
| env | `CARGOBIKE_SERVER_PUBLIC_URL` | `server.public_url` |
| env | `CARGOBIKE_SERVER_DATABASE_URL` / `CARGOBIKE_SERVER_DATABASE_URL_FILE` | `database.url` / `database.url_file` (the `*_FILE` path is READ, not interpolated) |
| env | `CARGOBIKE_SERVER_LOG_LEVEL` / `CARGOBIKE_SERVER_LOG_FORMAT` | `logging.level` / `logging.format` |
| env | `CARGOBIKE_SERVER_BOOTSTRAP_API_KEY` / `…_FILE` | the dev/localhost bootstrap key (auth; hashed at rest) |
| env | `CARGOBIKE_SERVER_GITHUB_APP_ID` | `providers[github].auth.app_id` (stamps — creates — the github entry when the file declares none) |
| env | `CARGOBIKE_SERVER_GITHUB_PRIVATE_KEY_FILE` | `providers[github].auth.private_key` (file-shaped; required with the `APP_ID` stamp) |
| env | `CARGOBIKE_SERVER_GITHUB_API_URL` | `providers[github].api_url` (GHES) |
| env | `CARGOBIKE_SERVER_GITHUB_WEBHOOK_SECRET_FILE` | `providers[github].webhook_secrets` (the file's own values win where declared) |

Health/discovery (unauthenticated):

```bash
curl -s http://localhost:8080/api/v1/live # 200 always
curl -s http://localhost:8080/api/v1/ready # 503 while a standby
curl -s http://localhost:8080/api/v1/clientconfig
```

## Tests

```bash
CARGOBIKE_TEST_DATABASE_URL=postgres://... cargo test -p cargobike-server
```

- `tests/authed_lifecycle.rs` — API-key auth over an in-process server:
  idempotent create, filters, problem documents, cancel/delete rules.
- `tests/oidc_roundtrip.rs` — locally issued RS256 tokens through the trust
  policy (claims, audience, expiry).
- `tests/sighup_reload.rs` — the hot-reload swap without a restart.
- `tests/retry_endpoint.rs` — the failed-release fork completing at the
  same ID (attempts' `fork_from` + the fork's own id), the `--new` copy
  with `retried_from`, the 409/404 guards.
- `tests/supersede_e2e.rs` — the supersede chain over the HTTP API
  (F-70/F-72/F-73): the registry's `concurrency: supersede` rides the
  snapshot, the higher-versioned POST takes the lease over (the old
  release `Superseded`, its CR closed, B's the open one, the event log
  hash chain intact), and a LOWER version is REJECTED with
  `ConcurrencyRejected` while the holder runs. Each test runs its own
  APPLICATION — the per-(application, environment) lease row must
  never cross between the binary's parallel tests.
- `tests/webhook_receiver.rs` — signed deliveries end-to-end: the tag-push
  creating the release (the fail-closed skip on the ruleset-capable default),
  the closed-PR correlation waking a waiting release to `Completed`, the
  401/404/ignored/dedupe surfaces. Delivery ids are port-tagged: a recorded
  workflow's replay would satisfy the duplicate-detection FOREVER, so each
  test run gets fresh ids.
- `tests/availability_e2e.rs` — F-10's verified-path availability E2E.
- `tests/discovery_e2e.rs` — §4.13a's E2E: the listing carries the discovered
  virtual app (org source), the extends override, and the collision keeping
  the explicit entry; a discovered app runs the full create against the
  DISCOVERY repository (edit lands, CR opens, cancel's cleanup closes it).
  Its config fixtures write YAML as real-newline string literals — a `\`
  line continuation eats the next line's leading spaces, which once
  de-indented the `- name:` entries into config that never parsed, and the
  suite's boot-failure skip made that look green (every `test_server` boot
  failure prints its reason now; grep the suite output for `skipping:` —
  an E2E that never booted is a vacuous pass).
- Config unit tests cover the secret shapes, the interpolation fail-fast,
  and the `${VAR:-default}` default syntax.

Without `CARGOBIKE_TEST_DATABASE_URL`, the `cargobike-testsupport` dev
dependency provisions a throwaway Postgres container per test process
(Docker present) or skips with the reason printed (no Docker). See
[`AGENTS.md`](AGENTS.md) for contribution rules.
