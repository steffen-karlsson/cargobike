# Code audit vs PRD Phases 1–4 — TODO

> Built 2026-10-01 by reviewing every crate against `docs/PRD.md` (§16 Phase 1–4
> task lists, §14 test strategy, and the F-requirements they cover).
> Items are ordered by impact within each section. Checked boxes are done.

## 0. The one structural finding (blocks everything below)

- [x] **The server depends on `cargobike-engine` (+ the GitHub provider).**
  `crate::engine::host` builds the services from the config and boots DBOS
  at startup: the interpreter, the cleanup workflow and the reconciler
  loop register before `launch()`; the `releases` table's join over the
  `cr_correlation` rows is the production signal seam.
  - [x] The interpreter starts at create: the provision compiles the
    registry's template, stages the environment's inputs (repo/edits/
    commit-message/custom), computes the snapshot's content hash, and
    `start_with` addresses the deduplicating workflow id
    (`cargobike/interpret/<release_id>`).
  - [x] The cancel endpoint stops the workflow (`DBOS::cancel` on the
    attempt's id) and starts the cleanup (targets read the release's
    recorded CRs; the comment/branch/lease work runs as its own workflow).
  - [x] The supersede chain lands in the engine: on the won transfer the
    arriving release cancels the old attempt (the DBOS recordable
    cancel from inside the workflow), marks the old environment
    `Superseded` (the rollup's terminal), and starts the cleanup child
    with the hand-over (`superseded_by`; the deterministic child id
    joins replays). The services carry the DBOS handle + the cleanup
    ref, so the engine no longer needs the server to cancel.
  - [x] The supersede chain's SERVER side: the provision's
    precedence half — the registry's per-environment `concurrency`
    (F-31/F-70, R11: security-relevant settings are registry-only)
    now OVERRIDES the template's default on the compiled snapshot
    (`From<ConcurrencyValue> for ConcurrencyPolicy` in core; without
    it the registry's value was silently ignored on the server path,
    the engine's tests having driven the policy through the
    template's own field). The chain's E2E over the HTTP API
    (`tests/supersede_e2e.rs`): A parks at its merge wait holding the
    lease, the higher-versioned B POSTs after — the registry's
    `concurrency: supersede` rides B's snapshot — A reads `Superseded`
    with its CR closed by the cleanup and B's own CR the single open
    one, A's event log records the `environment-superseded` terminal
    with the F-113 hash chain re-verifying, and the superseded
    release's F-105 snapshot stays inspectable. F-72's guard over the
    API: a LOWER version POSTed while the higher holds is REJECTED,
    not a supersede — the create answers 202 (the refusal is the
    lease's, not the API's) and the release fails
    `ConcurrencyRejected` while the holder stays Running.
  - [x] The provider instances build from the config
    (`GithubProvider::new_with_api_url`; the App's identity + a pinned
    `installation_id`; extension-served providers log and skip until the
    transport lands). The credentials resolve from the config's `secrets:`
    section. The HTTP seam runs the full F-117 SSRF set: the built-in
    deny ranges (v4 loopback/link-local/RFC1918, v6 loopback/ULA) are
    never removable — the `deny` list only EXTENDS, the `allow` list
    is the one exception path — every resolved address is checked (a
    name with one refused record is refused whole), the connect is
    PINNED to the checked addresses (the rebinding defence), every
    redirect hop re-passes the same gate (limit 5), the environment's
    proxies are never consulted, and the config's explicit proxy is the
    only one (`tests/egress_guard.rs`).
  - [x] The leader-election fence (F-131/F-136): `leader` elects on
    `pg_try_advisory_lock` over ONE dedicated held-for-life
    connection (never pooled; `leader_election.database_url` defaults
    to `database.url` and must bypass PgBouncer transaction pooling),
    with a ping watchdog reporting `Lost` the moment the connection
    dies — the boot's fence stops the executor and exits the process
    (two active executors are the one unrecoverable state). The
    standby launches NO DBOS executor, reports `ready` 503, refuses
    mutations with the standby problem (reads still serve), and —
    the rolling-update promise — verifies webhook deliveries and
    enqueues them by name (`dbos::Client` onto the internal queue, the
    same schema the leader's executor polls) so a tag push landing
    during a replica swap is never lost. On lock loss the standby
    promotes on its next retry and activates its executor. Tests:
    guard-level (contention, a real `pg_terminate_backend` fence,
    promotion, the disabled immediate win — on a test-isolated lock id)
    plus two E2E binaries (the standby surfaces with the webhook
    enqueue the leader runs; the child-process leader fenced by a real
    terminate with the standby promoting and running a create),
    serialised across processes by a session advisory suite lock.
  - [x] Recovery: the app-version filter is set (the binary's
    version) and the restart recovery is now E2E-tested
    (`tests/restart_recovery.rs`): a release parked at its merge wait
    when the executor dies (the boot's `instance.shutdown()` — DBOS's
    control-signal semantics leave interrupted rows PENDING, the same
    state a SIGKILL leaves; the real-kill half is the engine crash
    harness's), a fresh server boot over the same deployment schema
    recovers it (the row's `recovery_attempts` proves the adoption),
    replays the recorded steps, re-parks at the durable recv, and the
    merge event delivered to the NEW boot completes the release — with
    the convergence assertion (one branch, one commit, one CR) proving
    the recovery re-acted nothing.

## 1. Release status is now written (PRD §4.1/§5.3, F-38)

- [x] The engine gained `status.rs`: the `ReleaseStatusStore` trait and
  its sqlx implementation. The interpreter records the attempt, the
  environment's running/waiting/pending-approval states, the CR
  reference, and every terminal phase; the release's phase is the
  rollup (canceled > superseded > failed > completed only if all
  terminal-ok > pending-approval > running). The writes run as durable
  steps and carry the conditional-update guard (`AND NOT terminal`),
  so the cancel's phase never gets resurrected by a stale write.
- [x] The release document served by `GET` now carries the live status
  (`status.environments`, the CR references, the attempts, the
  `Running` phase).
- [x] The set_phase document bug is fixed en route: the status store
  syncs the phase/terminal columns with the document's status text in
  every write.
- [x] The snapshot content hash is real: sha256 over the canonical
  JSON of the template + the release identity + the inputs + the
  pinned step-type versions (`snapshot_content_hash`).
- [x] The remaining status surface: the event-log writes and the SSE
  `watch` landed (Phase 5.4's server half); the CLI's `release watch`
  consumer is the open §5 item below.
  - F-111/F-113: `cargobike-engine/src/eventlog.rs` — every transition
    appends (the interpreter's `status_write` seam, one event per
    durable step with a DETERMINISTIC id `{release}/{attempt}/{label}`
    and `ON CONFLICT (id) DO NOTHING`, so a re-executed step converges
    on the first append; the API's create/cancel seams and the
    supersede/reopen paths append directly). Appends serialise per
    release on the release row lock (`FOR UPDATE`), assign the
    per-release sequence under the lock, and chain
    `hash = sha256(prev || canonical-json)` (second-precision `at` —
    Postgres keeps microseconds, so a nanosecond would hash
    differently than the row stores; both read the same
    `OffsetDateTime`). Migration `0006` adds the `prev`/`hash`
    columns. The known trade-off, documented in code: a FAILED append
    warns and does not fail the write (the status fact is primary;
    the release's liveness wins).
  - F-105/F-116: `GET /api/v1/releases/{id}/events` — cursor-paged by
    the per-release sequence (`after`/`limit`), every item carrying
    `hash`/`prev` so a reader re-verifies the chain (both E2Es do:
    the engine supersede test and the authed lifecycle recompute the
    hashes).
  - F-105 (the snapshot half): `GET /api/v1/releases/{id}/snapshot`
    — the create-time provision PERSISTED with the row (migration
    `0008` adds the `snapshot` JSONB; the create core binds its
    serialised `ReleaseSnapshot`) and served verbatim under
    `release:read`. The purity rule (the interpreter is a function of
    the snapshot) is what makes serving the PINNED one the honest
    answer — not a re-provision against a registry that may have
    moved since; the endpoint follows the row out on delete while
    F-114's event log stays (the E2E proves both sides: the served
    template/release identity/step-type pinning/content hash, the
    403 without `release:read`, the 404s for unknown and deleted
    releases).
  - F-102: `GET /api/v1/releases/{id}/watch` — SSE over the same
    table (a 250ms poll; `Last-Event-ID` resumes at the break, each
    frame's `id:` is the sequence, `event:` the kind), closing once
    the release is terminal, with a settle drain first (the terminal
    flag flips microseconds before the cancel's own event appends —
    the only post-terminal writer). The authed lifecycle's E2E
    streams a live release, cancels it mid-stream, and asserts the
    events and the close.
- [x] The status's actor/CiContext half (F-83/F-84): the create stamps
  `status.actor` (the verified `(issuer, subject)` + display name)
  and `status.ci` (claims-built; the Actions provider label keys on
  the real issuer) into the release document; the webhook path
  records the verified delivery's sender (F-97).

## 2. Provider-side security checks wired to the engine (PRD §4.5/§4.7/§4.12)

- [x] **F-65 branch protection enforced at the change-request step**: the
  registry's `require_branch_protection` (default `true`) rides the
  snapshot's per-environment inputs; the step's create path checks the
  provider's capability first (an incapable provider is a refusal, not
  a skip), then `check_branch_protection` on the base branch — no
  protection record or no required reviews is a permanent failure. The
  gate runs only when the step is about to create: a recovery replay
  that finds its own CR never re-fails on a mid-flight protection
  change (F-19 safety). Unit matrix in `builtin.rs` (capable/incapable,
  protected/unprotected, opt-out, found-CR replay); the mock provider
  models a review-protected `main` so every lifecycle path runs the
  gate.
- [x] **The correlation stamp happens**: the interpreter stamps the
  `(provider, repo_id, cr_number) → (release, environment, wait-step,
  attempt)` row right after the change-request step's checkpoint (a
  durable, idempotent upsert), using the engine context's own workflow
  id; the environment's status carries the CR reference at the same
  boundary. The integration stamp the test used to simulate is gone —
  the engine's write is the path now.
- [x] **F-95/F-4 version verification, remainder**: the scheme check at
  create is live (`VersionNotVerified` on a bad version; 6104d43) and the
  webhook's tag-push path extracts the version from `tag_format`. The
  per-shape verification is wired at the create's choke point: the
  provider trait grows `tag_sha` (the GitHub impl dereferences annotated
  tags to their commit; the mock serves seeded state, `seed_tag`),
  `ProviderCaps.tag_lookup` gates it and the create FAILS CLOSED when a
  `require_tag` app meets an incapable provider. OIDC creates verify the
  token's `sha` claim against the tag's commit, API-key creates demand
  "tag exists" (or verify a body-supplied SHA), webhook creates verify
  the payload's SHA against the provider's tag object (§3 US-1, §9.3).
  Roundtrip coverage: the oidc suite seeds the mock's tag and asserts a
  matching claim creates while a mismatching claim refuses with 400
  `VersionNotVerified`; the webhook suite's pushes seed their tags; the
  sighup fixture (a spawned process, no provider) runs with
  `require_tag: false`.
- [x] **F-82 tag protection enforced at the trigger**: only one trigger
  exists today (the webhook's tag push); its creator runs
  `check_tag_protection` and skips fail-closed on the default-true rule
  (the receiver's E2E asserts it against a protection-incapable
  provider, and the provider's ruleset logic is wiremock-covered in
  4.9's lifecycle suite). Launchpad/other triggers: n/a in v1.
- [x] **F-10 verified-path labels** (the `cargobike validate --resolve`
  half stays with the `validate` item below — `validate` does not
  exist yet, so the strict mode rides that build): the boot check
  runs before the API serves — the declared `source.path` is compared
  against the provider's `get_repo_path` over a PATH-LESS probe (the
  GitHub provider short-circuits a declared label to itself, so the
  probe must not carry it); mismatch, provider error, or an unknown
  provider = the application is *unavailable*, fail-closed (the
  server does NOT fail). Unavailable apps: the create refuses 409
  naming the reason (the idempotency-key replay still answers — the
  caller owns that release), `GET /api/v1/applications` (F-106's
  first half, now real; `/templates` still pending) surfaces the
  state, and the background sweep
  (`reconciler.verified_path_interval`, default 1m, configurable so
  the E2E watches the heal converge in ~1s) re-verifies against the
  CURRENT config — a renamed-back repo heals without a restart.
  Case-insensitive compare (GitHub paths are case-preserving but
  case-insensitive; a case-only mismatch would be a permanent false
  alarm). `cargobike application list` renders the state (CLI F-106
  half). The mock provider grew scripted repo paths
  (`set_repo_path`, `fail_next_path_lookup_for` — one-shot,
  repo-keyed like the commit failure). E2E:
  `test_mismatched_path_label_refuses_then_heals` (boot mismatch →
  listing + refusal → rename-back → sweep heals → create passes →
  drained); unit: the availability module's seven cases.

## 3. Queue wake, event log, and remaining Phase 3 seams

- [x] **Queue-policy wake (F-71)**: `release_lease` reads the status
  store's `waiting_releases(application, environment)` (the jsonb
  scan) and sends `Signal::LeaseReleased` to each waiting attempt's
  workflow over `lease/{environment}` with the lease-release event's
  idempotency key; a missed send degrades to the wake-timeout re-poll.
  The dedicated wake E2E (a queued release actually waking) is still
  untested (§9).
- [x] Reconciler production seam: `SqlSignalSource` over the `releases`
  join (`engine.rs`'s PendingReleaseSource impl), registered with the
  reconciler at boot.
- [x] Reconciler efficiency: ETag conditional requests and batched GraphQL
  lookups (F-69, 4.3) — the CR GET carries the last ETag as
  `If-None-Match` (a 304 answers from the provider's TTL cache: the
  request still happens but costs no primary-rate-limit quota), and the
  sweep batches its page's rows per provider through the new
  `Provider::get_change_requests`, which the GitHub provider serves as
  ONE GraphQL `nodes` request per repository (keyed by the REST lookup's
  cached global node id; uncached CRs prime via REST; any GraphQL
  failure falls back per-row REST for the group — correctness first).
- [x] Cleanup workflow body: each compensation (CR close, branch
  delete, lease settle) now runs inside its own `dbos::step` with a
  bounded retry policy (transient provider wobble retries 3×; a
  permanent failure is recorded and the cleanup moves on; an
  already-gone CR/branch is converged, not an error). A crash
  mid-cleanup resumes at the same compensation instead of re-running
  provider work.
- [x] F-34 reservation: `StepRegistry::register` refuses `wait`-shaped
  control names and `builtin/`-prefixed types (`StepRegistryError::
  Reserved`); the engine's own install goes through
  `register_built_in`, and the unit test refuses all four shapes
  (`wait`, `wait: merge`, `wait/merge`, `builtin/http-call`) while an
  unreserved sidecar name still installs.
- [x] Implicit set-status on concurrency refusals (F-38/F-74): a
  `reject` policy (or the supersede guard's refusal) used to exit the
  workflow silently — the release stayed `Running` forever. The
  enter-failure paths now write the environment's terminal `Failed`
  with `ConcurrencyRejected` (`test_reject_policy_fails_the_environment_
  in_the_document`); the integration tests also wipe their own lease
  rows, so reruns against the shared fixture DB no longer meet a
  version-less leftover holder.

## 4. CEL / engine knobs (F-27, F-40)

- [x] The CEL knobs wire: `engine.cel.max_expression_length` flows from
  the server's boot into the interpreter services' `Limits` and the
  contexts check against it (a unit test pins the bound's refusal);
  `engine.cel.max_cost` stands for the depth bound — cel 0.14 exposes
  no runtime-cost API (the substitution is documented in the spike doc
  and boot-noted when a non-default is configured).
- [x] F-40 / `engine.max_step_output` is enforced: the interpreter's
  step dispatch checks the serialized output's byte size before the
  checkpoint; over the cap is a permanent step refusal (the
  integration test runs a 4-byte cap and asserts the release fails
  naming the cap).

## 5. CLI gaps (PRD §3, §4.8, §9.7, Phase 4 tasks 4.6/4.7/4.8)

- [x] **GitHub Actions OIDC token exchange works (US-1, 4.5)**:
  `ci::actions_token` exchanges the request token for an audience-scoped
  ID token (the flag/env/default audience); `Client::bearer_for` mints on
  the `github-actions` shape (unit + binary E2E against wiremock, incl.
  the request-token header and the audience query param).
- [x] **`release watch` (4.7) landed** — `cargobike-cli/src/watch.rs`:
  SSE over `reqwest-eventsource` (a broken stream reconnects carrying
  `Last-Event-ID` automatically; the server honours it — the lifecycle
  E2E asserts a `Last-Event-ID: 1` stream skips the first event and
  still reaches the close), `--until <environment>` with `Skipped` =
  exit 0 + message, US-4's whole matrix (0/1/2/3 + the client
  10/11/12: a refused bearer is 10, a dead server 11, an unknown
  release's 404 is 12), `indicatif` spinner on a TTY with plain event
  lines in CI, and `create --wait` now rides the same watch (the 1s
  polling stopgap is gone). The wiremock suite drives the binary
  through every exit code; wiremock's `set_body_string` stamps its
  own `text/plain` mime over any header, so the SSE lane answers via
  `set_body_raw(bytes, "text/event-stream")`.
- [x] **`cargobike validate` (4.8, US-13) landed** — the offline verb
  over the SHARED code (three groundwork commits moved the pieces to
  core so the CLI — which must not depend on engine/server, A.14 —
  runs the same rules): the template compiler
  (`core::template::compile`, F-30/F-27a), the config value types
  (`core::config`), and the pure registry rules (`core::validation`,
  F-80/F-99a/F-147). The verb parses the server config + the
  `templates.directory` YAML, collects EVERY failure in one pass,
  and renders miette diagnostics (parse failures carry the file's
  line/column span). The acceptance matrix is wired: valid → pass
  with counts; unconstrained OIDC trust → fail; a gate/`${{ }}`
  parameter referencing a non-existent input → fail (a new shared
  rule: the offline `inputs.<name>` reference check, run by the
  server's boot too); `step_groups` compile and resolve (the
  compiler's include expansion rides the per-application compile).
  The argon2 hash check splits honestly: the shared rule verifies
  the PHC shape (never stricter than the boot check — pinned by a
  test), the server's boot keeps the exact argon2 parse. The
  `--resolve` mode (F-10's provider-resolving strict path check)
  landed: the offline pass plus every declared `source.path` verified
  against its provider's own truth — the github provider built from
  the config's credentials (the provider crate joined the CLI's deps;
  no database, G-10 holds), probed PATH-LESS (`get_repo_path`; a
  probe carrying the label short-circuits to itself in the provider),
  fail-on-error: mismatch, provider error, or an unbuilt transport is
  a validation failure (the boot's fail-closed-unavailable is the
  twin). Tests: wiremock GitHub (the match, the mismatch naming both
  paths, the provider error, the unbuilt transport, the
  no-declared-path skip) plus the binary contract (exit 0/1 through
  assert_cmd).
- [x] `release retry <id> [--new]` landed: the server's `POST
  …/releases/{id}/retry` forks the failed attempt in place
  (`ForkFrom::LastFailure` reads the rows' error column; the attempt
  record appends with `fork_from`; the re-arm drops the row's
  terminal flag), `--new` copies to a fresh row with `retried_from`;
  the CLI verb covers both (guards: 404 / non-failed 409).
- [x] Approvals endpoint (F-59/F-96/F-20b, Phase 5.5) —
  `POST /api/v1/releases/{id}/approvals` records one decision per
  principal per step of the CURRENT attempt (migration `0007`), runs
  the approvers policy (selector match, `allow_self_approval` default
  off against the VERIFIED creator, `allow_machine_approvers` default
  off, bootstrap keys never), refuses 409 unless the environment is
  `PendingApproval` AT THAT step (the new `pending_step` the engine
  half stamps), counts DISTINCT principals to `required` (head-SHA
  bound), fires a reject immediately, and starts the engine's
  `cargobike.approval.v1` workflow (signal + hash-chained event) once
  the threshold crosses. The E2E drives both-required machine
  approvers, the 403s, the 409s, the threshold, the reject's
  `ApprovalRejected`, and the self-approval refusal. The CLI verb
  (`release approve <id> --environment <env>`, F-59/4.6) landed with
  it: `--step` defaults to the document's `pending_step`,
  `--decision approve|reject` (default approve), `--comment`; the
  below-threshold response prints the recorded count, the fire prints
  the advance, and refusals surface the problem detail (wiremock
  suite, matcher-as-proof).
- [x] `release list --since` present: an RFC 3339 stamp passes through; a
  humantime duration (`24h`) converts to now-minus (query encoding is a
  small private helper; the server's refusal surfaces unknown inputs).
- [x] `release get --events` (US-3): the table adds the log's
  `sequence, at, kind, environment, reason` rows after the document's
  (release-level events keep the blank environment column); JSON/YAML
  wrap as one parseable `{release, events}` document. Wiremock drives
  both formats through the binary.
- [x] **`-o` obeys the format now (F-108/F-145)**: every verb renders the
  resolved format; `CARGOBIKE_OUTPUT` fills in when the flag is missing
  (E2E: `-o json`, `-o yaml`, the env format on list/get).
- [x] `--auth`/`CARGOBIKE_AUTH` (none|api-key|exec|github-actions; exec keeps
  the context's shape, api-key materializes CARGOBIKE_API_KEY{,_FILE}) and
  `--ca-file`/`CARGOBIKE_CA_FILE` + `~`-expansion on CA/key file refs.
- [x] CI env assembly: `ci::CiContext::from_environment` now rides the
  create body as UNTRUSTED annotations — `CiContext::annotations()`
  (`ci`, `ci.repository`, `ci.sha`, `ci.run-id`, kebab-case keys), the
  CLI's `release create` attaches them when the Actions environment is
  present, and the server stores the flat string map verbatim in
  `metadata.annotations` (F-84's whole shape: the verified claims stay
  the authority — a body value can become nothing else). The refusal
  is strict: a structured annotation value or a non-object
  `annotations` field is 400 `InvalidRequest` naming the annotation;
  the webhook and retry paths carry none. E2E: the authed lifecycle's
  create roundtrips the annotations and refuses the structured value;
  the CLI's wiremock create asserts the annotated body inside the
  Actions environment (the `body_partial_json` matcher is the
  whole proof).
- [x] List paging: the CLI's list walks the cursor — while a page
  says `has_more`, the next request carries `after=<cursor>` and the
  items accumulate until the pages run out (the rendered output is
  the union). E2E: a wiremock two-page surface asserts both pages'
  rows render.
- [x] `~` expansion for `ca_file`/key/CA file refs: the resolution walk
  tilde-expands the context's `ca_file`, the flag's `--ca-file`, and the
  api-key override's `CARGOBIKE_API_KEY_FILE`; the client's secret-ref
  materialisation expands too (unit + E2E). The config-doc example no
  longer lies (the README texts note the expansion).

## 6. GitHub provider gaps (4.1–4.3)

- [x] **GHES `api_url`** (F-44): the config's `api_url`/`web_url` feed
  `GithubProvider::new_with_api_url` at the server's provider build
  (engine.rs); GHES builds verified by the provider's unit tests.
- [x] **Per-repo installation lookup (F-122, 4.1)**: `GithubAuth::App`'s
  `installation_id` is now `Option` — present = the pinned static
  client (today's behaviour, AND the webhook receiver's installation
  allowlist, F-51); ABSENT = per-repo resolution: every call resolves
  `GET /repositories/{id}/installation` on the app-level client and
  mints a token scoped to that single repository
  (`create_installation_access_token` with `repository_ids: [id]` +
  the README's permission table as the `permissions` subset — a mint
  can only NARROW the installation's grants). The minted clients
  cache per repo id until a minute before expiry and INHERIT the
  provider's `api_url` base (a fresh builder would default to
  github.com — found the hard way in the wiremock test, which was
  calling the real GitHub). The provider's `from_octocrab` Deref
  shortcut is gone (no single client exists in per-repo mode); every
  trait method resolves its client through `client_for` first (the
  static shapes return the one client, zero overhead). Wiremock E2E:
  `test_per_repo_calls_mint_a_repository_scoped_token` — the mint
  body asserts `repository_ids` + the permission subset, the op rides
  the minted token (`Authorization: Bearer ghs_minted_for_42`), and
  the second call re-mints nothing (the cache holds).
- [x] Minimal GitHub App permission set (4.1/F-66): documented in the
  provider's README — the permission table (metadata/contents/
  pull requests/issues/commit statuses/administration/rulesets), the
  webhook note (signature verification needs no API permission),
  the `allow_direct_commit` bypass caveat, and the installation-scope
  recommendation.
- [x] `graphql_client` typed queries (4.3): the reconciler's batched
  lookup rides a `graphql_client`-generated query
  (`graphql/reconciler_pull_requests.graphql`) checked at compile time
  against a trimmed GitHub SDL (`graphql/schema.graphql` — the object
  types and fields the query touches; committing GitHub's full
  introspection dump for one query would be worse). The ad hoc
  `enablePullRequestAutoMerge` payload remains — octocrab's own
  typed surface, and the reconciler's query is generated.
- [x] `update_branch` returns `Unsupported` (F-46): reconciled as a
  documented v1 deviation — no v1 step type consumes the op (the
  `update-branch` step is v1.1), and octocrab 0.54 has no wrapper for
  the branch-update endpoint (its `merge_upstream` is fork-only), so
  the implementation (raw request or git-refs fast-forward) lands
  WITH its consumer. The deviation is spelled out in the provider's
  README.
- [x] `pull_request.closed` normalisation carries `repository_id` (the
  `base.repo.id`, `repository.id` fallback) and the `sender.login` — the
  correlation's full key and the actor both survive; the normalise lives
  in `cargobike_core::webhook::normalise_github` (the provider + the
  mock share it).
- [x] Installation + repository allowlist check during webhook
  normalisation (4.4 / 8.1): the normalised event now carries the
  delivery's repository path (the tag push's `repository.full_name`;
  the CR close's `base.repo.full_name` with the delivery repository's
  as fallback) and its `installation.id` — both `#[serde(default)]`,
  so old persisted events stay readable — and the receiver enforces
  F-49/F-51/F-92 on them: a pinned `auth.installation_id` refuses
  foreign installations; `repositories.deny` globs win;
  `repositories.allow` is deny-by-default (a path-less delivery can
  never match — fail-closed); no pin and no `repositories` block =
  the unscoped v1 default. Out-of-list deliveries are acknowledged
  202-and-ignored (the signature already proved the sender — a
  violation is a mis-scoped App, not a probe to give feedback to)
  with the reason logged. globset with `literal_separator` (F-92's
  anchoring). Unit: `http::tests` covers unscoped/pin/deny-wins/
  pathless; E2E: the receiver suite's allowlist boot (allow +
  deny-list injected) drives four deliveries — accepted, not-allowed,
  deny-wins, path-less — and only the allowed one creates a release
  (run-unique versions: the shared fixture DB's non-terminal dedupe
  would otherwise turn the accepted create into a duplicate); the
  accepted release drains (CR-recorded, cancel, delete).

## 7. F-32a provision-time checks (registry ↔ template)

- [x] "Every environment must supply every per-environment input"
  (F-32a) is enforced at the create's choke point: the provision
  checks the staged env inputs against the template's declared
  `environment_inputs` (nulls count as missing) and refuses with 400
  naming the environment + the input. The second half of the old
  claim was stale — the registry's `repo`/`edits`/custom-inputs /
  app-wide `inputs` stamping lives in the SERVER's provision
  (`provision_snapshot_parts`), not only the harness binary; the
  interpreter resolves `${{ env.inputs.* }}` off the staged
  snapshot. E2E: `bare-service` (an environment without the
  template's `repo` input) refuses the create.
- [x] Registry environment `change_request.{title,body,labels,draft}` appended
  to template `with` per R11: the provision stamps the registry's
  block into the snapshot (the same well-known env-input ride as
  `require_branch_protection`), `EnvRef` carries it as
  `ChangeRequestEnv`, and the `change-request` step applies R11 —
  title/body REPLACE the template's `with` values, labels APPEND to
  the template's list, draft forces the flag (F-144's `with.draft`
  is read too, both YAML shapes). The trait's
  `create_change_request` grows the `draft` param (octocrab's
  create-PR builder carries it; the mock records title/labels/draft
  for the E2E read). En route, F-147's missing halves for these
  fields landed: the provision RESOLVES the placeholders
  ({application}/{environment}/{version}/{release_id}/{release_url} +
  `{{`/`}}` escapes; commit_message included — it also resolved
  nothing before) and boot validation refuses unknown placeholders
  in `commit_message` and `change_request.{title,body}`.

## 8. Auth / API polish (Phase 2 leftovers + §9)

- [x] OIDC discovery (F-77, 2.5): the JWKS URL resolves through the
  issuer's discovery document (`{issuer}/.well-known/openid-configuration`
  → `jwks_uri`, cached 1h per issuer) — the GitHub Actions issuer's real
  `/.well-known/jwks` path works without a `jwks_url` override now; the
  `jwks_url` entry override still wins, and the legacy
  `{issuer}/.well-known/jwks.json` guess is the logged fallback for
  issuers without discovery.
- [x] JWKS refetch-on-unknown-`kid` with rate limiting: an unknown kid
  forces one refetch per URL per 30s window (a `moka` entry marker),
  then the selection (kid match, single-key fallback) runs again; a
  rotation validates without waiting out the 5m cache TTL and a kid
  storm cannot hammer the issuer (`tests/oidc_roundtrip.rs` counts
  the JWKS hits: 1 cached, 2 after the rotation, still 2 after the
  storm probe — also the §9 rate-limit test item).
- [x] `CiContext` extraction from token claims (F-83) and F-84
  "verified values from claims, not body": a token carrying
  `repository_id` describes a CI run, so `decode_oidc` builds the
  `CiContext` (provider label keyed on the issuer — the real Actions
  issuer → `github-actions`, else `oidc`; repository/workflow_ref/
  run_id off claims; run_url synthesised from the verified pair for
  Actions) and the create stamps `status.actor` (the verified
  `(issuer, subject)` + display name) and `status.ci` into the release
  document. The webhook path records the verified delivery's sender
  as the actor (issuer `webhook/{provider}`, F-97). The roundtrip test
  runs the REAL Actions issuer through the `jwks_url` override and
  asserts both status halves; en route its silent boot-skip was fixed
  (the stub template lacked `environments`), and the single-key JWKS
  heuristic now answers only kid-less headers so a declared unknown
  `kid` reaches the rotation refetch.
- [x] Application groups (§4.13a, the planned 2.7a) landed — the shared
  machinery lives in `cargobike-core::groups` (the CLI's validate shares
  the resolution; a deliberate PRD-table deviation, written in the
  commit): `MatchPattern` (placeholders capture INSIDE segments —
  `apps/{application}/{environment}.yaml`), `discover` (per-env
  `match` replaces the global pattern; skips carry reasons),
  `materialise` (`{application}` resolved in `edits[].file`; the env's
  `repo` defaults to the DISCOVERY repository), the `extends` merge
  (maps deep, lists replace, `source` whole; the env bools do not
  inherit — serde cannot distinguish unset, documented), `resolve`
  (raw entries → the resolved registry; explicit apps must declare
  `source`/`template`). The server's `discovery.rs` runs the boot scan
  + the periodic rescan (each group on its own interval; every config
  change — a SIGHUP reload — triggers an immediate rescan) over
  `list_tree` (the truncated-tree refusal), the registry REBUILDS
  from the explicit applications each pass (deleted files remove
  apps), the `extends` override wins (logged), a same-name collision
  without `extends` skips the discovered entry with the error logged
  (never a silent override), and F-93's `owner_id` authorization
  lives in `authorize_create` (any repo in the org via the
  `repository_owner_id` claim; a foreign org refuses — the unit
  matrix + the E2E: the discovered `billing` releases against the
  deployment repository end to end). The group's org-wide `source`
  needs no `id` (en-route config fix: `DiscoveryEntry.match` never
  carried its serde rename — the documented shape only parsed with a
  `match_` key).
- [x] `Idempotency-Key` header acceptance on create (F-109 second
  half): the key precedes everything — a retried create with the same
  key converges on the first attempt's release with 200 (whatever the
  body), a fresh key records `key → release` after the insert
  (first writer wins, `ON DELETE CASCADE` follows the release out so a
  deleted release's key provisions fresh). The lifecycle E2E covers
  202 → same-key 200 → delete → same-key 202.
- [x] `paused`-application rejection (F-142) enforced at the create: a
  paused application (or a release whose template contains a paused
  environment) is refused with 409 `StateConflict`, the detail naming
  what is frozen and the registry's reason. En route the audit's own
  claim was corrected: the `paused` shapes did NOT parse (an
  externally-tagged enum); they are untagged now (`paused: true` /
  `paused: { reason: ... }`, per-app and per-env). Deviation, called
  out: v1 refuses the create rather than freezing an in-flight
  release at the paused environment — snapshot pinning means a
  mid-flight pause needs a live pause/wake control plane, which is
  post-v1 work.
- [x] Curated env overrides list (F-125): the published list lives
  in the server README's "Curated overrides" table — the three flags
  (`--config`/`--listen`/`--public-url`), the six scalar envs
  (`CARGOBIKE_SERVER_{LISTEN,PUBLIC_URL,DATABASE_URL,DATABASE_URL_FILE,
  LOG_LEVEL,LOG_FORMAT}`), the bootstrap key pair, and the four
  GitHub provider env stamps — flag > env > file > default, the
  `*_FILE` paths read (never interpolated).

## 9. Test coverage vs §14 (what's untested that must be)

- [x] **Provider lifecycle over wiremock (4.9)**:
  `crates/cargobike-provider-github/tests/lifecycle_wiremock.rs` runs the full
  lifecycle against a mocked GitHub API (metadata by immutable id, branch
  create/read, fused edit+commit plus its no-op replay, pull create-twice,
  labels, comments, statuses, protection checks, GraphQL auto-merge, tag and
  release, branch delete). Found + fixed a real bug en route: the GraphQL
  result check now looks for the `errors` member (octocrab unwraps `data`
  itself).
- [x] `testcontainers` Postgres (PRD 1.4/2.9): done as the dev-only
  `cargobike-testsupport` crate (a new workspace member, never a
  `[dependencies]` entry of a product crate). Precedence:
  `CARGOBIKE_TEST_DATABASE_URL` (CI) wins, else ONE throwaway
  Postgres 17 container per test process (`testcontainers` +
  `testcontainers-modules`, `postgres:17-alpine` — parity with the
  spike script; the handle is leaked so the container lives for the
  process, the async cell ensures one per process, the container work
  runs on the blocking pool because a nested runtime cannot start on a
  runtime thread), else the tests **skip with the reason printed** —
  the silent skip (a bare `cargo test` quietly zeroing integration
  coverage) was the failure mode. Consumers: the engine suite's
  fixture + `leases_behaviour`, the server's five DB suites — all raw
  `std::env::var` reads routed through `database_url()`. The container
  path needs a Docker host (verified locally: with none, the suites
  degrade to the printed skip; with a container host they
  provision — the same code path, only the client differing).
- [x] Interpreter status writes + phase rollup: the rollup's unit tests
  (incl. the queue-Waiting→Pending fix) + the suites exercise the writes
  end-to-end (the attempts, the CR stamps, the terminals).
- [x] Supersede end-to-end (F-70/F-73/F-74): `test_supersede_cancels_the_
  old_attempt_and_cleans_up` — the lease's holder becomes B, A's release
  goes Superseded/terminal, A's CR closes and B's stays open.
- [x] Queue wake behaviour (F-71): the E2E lives in the engine's
  integration suite (`test_queue_wakes_when_the_lease_releases`) —
  A acquires the lease and blocks at its merge wait, B queues
  (`Waiting`, the holder still A), A's merge is noticed by the
  reconciler sweep (the merge wait is signal-driven), A completes,
  and the lease release sends `LeaseReleased` to B's waiting attempt:
  the holder flips to B and B's own CR opens (the run continued, not
  the 3600s wake-timeout re-poll).
- [x] Approval auth matrix (F-96): self-approval, distinct count, reject,
  409-while-not-PendingApproval, attempt+head-SHA binding — covered by
  the approvals endpoint's E2E + unit matrix (above) and the policy
  unit tests in `crates/cargobike-server/src/approvals.rs`.
- [x] Watch exit-code matrix (US-4) incl. Skipped-success and reconnects —
  landed with `release watch` (§5's tick above): the wiremock suite
  drives the binary through 0-completed/0-skipped/1-failed/2-canceled/
  3-timeout, 10/11/12-client, and the lifecycle E2E asserts the
  `Last-Event-ID` resume.
- [x] Fork reproducer (US-7's durable substrate), the cross-process kill
  during a wait: `crash_while_parked_in_the_merge_wait_converges` —
  the harness boots the waits template with NO milestone, the driver
  SIGKILLs once the CR is open and the workflow has settled into the
  parked `dbos::recv` (the raw kill, not the milestone hook — the
  hook fires at action steps only, and a parked wait is the state the
  hook cannot reach), the CR merges in the meantime (the mock's file
  state is the provider's truth), and the recovering process's
  launch-time sweep re-enqueues BOTH the interpreter (recorded steps
  replay, the recv re-parks) and the harness's own reconciler loop
  (registered every boot, started only by `start`; its killed PENDING
  row is the recovery's) — the sweep sends the merged signal into the
  durable topic, the re-parked recv consumes it, and the release
  completes with exactly one commit/CR/branch. The in-process
  `ForkFrom::LastFailure` half stays covered by
  `test_fork_retry_reruns_only_the_failed_step`.
  The work also root-caused the long-standing crash-harness load
  flake ("the kill milestone did not fire" under full-suite runs),
  which the reproducer's failures finally made reproducible: (a) the
  harness's app names repeat across suite runs while a lease OUTLIVES
  its release in the shared fixture DB — a stale holder from a
  previous run made `enter` refuse before any action step (the
  environment terminal-writes, the milestone never fires); the driver
  now wipes its app's lease/release rows before each case (the same
  `clear_application_rows` convention the in-process tests use).
  (b) a panicked test leaked its hold process, and with the shared
  default DBOS schema + executor id the orphan ADOPTED other boots'
  pending workflows and executed them against its own scratch — the
  harness now derives a per-boot schema from the release id, and the
  driver's `KillOnDrop` guard kills children on unwind. (c) the
  harness never seeded the release row (only the mock's side effects
  were asserted); it now seeds it with a boot-unique version (the
  non-terminal `(application, version)` key refuses re-runs whose
  previous row never terminalized). Three consecutive full `make
  test` runs green after the fix.
- [x] The webhook receiver's E2E (5.1/5.2):
  `crates/cargobike-server/tests/webhook_receiver.rs` — the signed
  tag-push, the closed-PR correlation driving the wait to `Completed`,
  a 401/404/ignored/dedupe.
- [x] F-120 secrets-in-DBOS-state scan test — the secrets invariant in
  `tests/engine_integration/`: a real interpreter pass records the returned
  request to prove the secret's flow, then scans `operation_outputs` and
  `workflow_status` (inputs/output/error) for the material.
- [x] ETag/refetch-on-unknown-kid rate limiting unit tests — the kid half
      is covered (`tests/oidc_roundtrip.rs`'s hit counter); the reconciler's
      ETag half is with the F-69 efficiency item below.
- [x] `${VAR:-default}` interpolation test (F-89): shellexpand 3.1.2 covers
  the default syntax; the server config test suite asserts it.

## 10. Standing documentation tasks (from the project instructions)

- [x] Per-crate `README.md` ×7 (crate purpose + usage + examples).
- [x] Per-crate `AGENTS.md` ×7 (develop/test/document/contribute + evaluation criteria).
- [x] Global `README.md` rewrite (was a 2-line stub) referencing the crate docs.
- [x] Global `AGENTS.md` (repo-level) referencing the per-crate files.
- [x] Keep both up-to-date per commit going forward (standing rule, now also
      encoded in the root `AGENTS.md` §"Standing documentation rule") —
      the rule is mechanically enforced (`make docs-check` refuses a
      changeset that touches `crates/<crate>/` without the crate's
      README/AGENTS pair; the pre-commit hook runs the check on the
      staged diff), and every commit this audit has produced updated
      the touched crates' pairs in the same commit. The item is a
      process invariant, and the invariant is now carried by the
      tooling, not by memory.

## 11. Supply-chain advisories with documented ignores (deny policy)

The CI deny job triaged 2026-12-17: three new advisories entered the
RustSec DB (chrono's unmaintained status — its maintainer archived
active development — and its ripples), plus three serde_json fixes and
one url fix that PATCH-BUMPED IN RANGE (`serde_json` 1.0.151 → 1.0.157
covers RUSTSEC-2026-0649/0650/0659 — the RawValue-from-Map skip, the
stack-overflow on deep `Value` parse, the bool-map-key message; `url`
2.5.8 → 2.5.9 covers RUSTSEC-2026-0592's nested-`blob:` origin
overflow). The three that could not bump carry commented ignores in
`deny.toml` with revisit conditions:

- [ ] `RUSTSEC-2026-0543` (`chrono` unmaintained): pulled only by
      octocrab 0.54; revisit with the next octocrab pin bump (an
      octocrab release off chrono, or the provider's own jiff
      migration).
- [ ] `RUSTSEC-2026-0542` (`humantime` unmaintained — it wraps
      chrono): humantime is a DIRECT dep the PRD's naming conventions
      (§2a) mandate for durations; replacing it (jiff) is a PRD
      approved-library decision, not a patch; revisit with the next
      PRD Appendix A revision.
- [ ] `RUSTSEC-2026-0620` (`curve25519-dalek` 4.x AVX-512 bug): only
      the AVX-512 backend is affected — aarch64 (the deployment
      target) uses the unaffected backends; the fix (5.1.0) is
      out of range behind ed25519-dalek 2's ^4 pin; revisit with the
      next octocrab pin bump.

The earlier triage (2026-11-15): every advisory either got the
patch-level bump (`tokio` AsyncFd unsound → 1.54, `rustls-webpki`
distrusted-intermediates → 0.103.17, `webpki-roots` emSign root →
1.0.12, `ctutils` constant-time → 0.4.4, `indicatif` 0.17 → 0.18 —
its `number_prefix` dependency is unmaintained) or a commented ignore
in `deny.toml`. The three ignores carry revisit conditions:

- [ ] `RUSTSEC-2026-0387` (`crypto-bigint` 0.5 timing): reachable only
      through a deliberate `jsonwebtoken`/`octocrab` major bump (the
      provider's pinned 0.54 surface rides the same line); revisit with
      the next octocrab pin bump.
- [ ] `RUSTSEC-2026-0440` (`astral-tokio-tar` unmaintained): test-only
      via `testcontainers` 0.27 (`cargobike-testsupport`); drop the
      ignore when testcontainers releases off the crate.
- [ ] `RUSTSEC-2024-0449` (`unsafe-libyaml` unmaintained): the PRD's
      approved YAML parser `serde_yaml_ng` builds on it; migrating to a
      safe-Rust parser (saphyr) is a project decision, not a patch.

## 12. The `cargobike-api` crate: PRD §16 rule 12's DTO home was a stub

The PRD's sequencing guidance (§16 rule 12) puts the shapes that
cross the server/CLI boundary in `cargobike-api` — "without an
explicit task, DTOs are defined ad hoc in the server and CLI, risking
duplication" — and the crate stayed a stub while exactly that
happened: the RFC 9457 problem document hand-built in the server's
`http::errors`, its title/detail pointer-parsed in the CLI's
`client.rs`, the error-code vocabulary forked three ways (the
server's constants, `core::error`'s release codes, the CLI discarding
the `code` member entirely). The api README even pointed at "the
phase audit itemises what moves here first" — an itemisation this
audit never had.

- [x] Batch 1 — the vocabulary and the problem document (the shapes
      the CLI parses TODAY): `cargobike_api::codes` (§10.2's HTTP
      table + F-8's release codes re-exported from core — the engine
      writes them into documents, so core owns the constants and the
      module is the boundary's single importable home; the shared
      codes `VersionNotVerified`/`ConcurrencyRejected`/
      `ChangeRequestModified` are the SAME codes in both tables by
      design) and `cargobike_api::ProblemDetails` (G-9's RFC 9457
      document + the `code` extension, a builder whose output IS
      §10.2's example, serde round-trips pinned). The server's
      `http::errors` re-exports the constants (every call site
      unchanged) and `IntoResponse` serialises the DTO — the wire is
      byte-identical (the authed lifecycle's problem asserts all
      still verify). The CLI's refusal parse is TYPED: the `Refused`
      error carries the vocabulary `code` (kept for branching callers;
      the stderr message keeps its shape), and a non-problem answer
      (a proxy's error page) keeps the raw-text fallback — never a
      silent skip.
- [x] Batch 2 — `CreateReleaseRequest`: the create body's ONE shape
      (§12's `POST /api/v1/releases`, F-84/F-95/F-109). The DTO owns
      the parse AND the canonical refusals
      (`CreateRequestProblem` — the missing `application`/`version`
      field-requireds, the structured-annotation refusal NAMING the
      annotation, the non-map refusal; each variant building its
      §10.2 problem). The server's handler is the parse plus a
      four-arm mapping to `ApiError` — the wire byte-identical (the
      authed lifecycle's annotation refusal and the oidc roundtrip's
      SHA paths pin it). The CLI's `create` serialises the DTO (the
      annotations ride the Actions context's map; no CI, no key —
      `skip_serializing_if` keeps the optional fields off the wire).
- [ ] The remaining shapes move one-batch-per-need (the rule 12 test:
      a shape is READY to move when a second process parses it): the
      release document bundle (the CLI's render reads it with
      pointers), `whoami`/`clientconfig` (the CLI consumes neither
      yet), the OpenAPI surface (§5.9), and the typed client behind a
      feature.
