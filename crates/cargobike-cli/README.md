# cargobike-cli

_The release lifecycle in your terminal (and CI): no database, server API only._

## Purpose

`cargobike-cli` builds the `cargobike` binary (: no DB dependencies). It
talks to a Cargobike server over the REST API, resolves its target from named
contexts with a strict precedence (flag > env > context > `defaults` >
built-in), authenticates with one of four auth shapes, renders output as
`table|json|yaml`, and maps every failure to a documented exit code (US-4).

Components:

| Module | Contents |
|---|---|
| `config` | The CLI config file (`CARGOBIKE_CONFIG`, default `~/.config/cargobike/config.yaml` or `$XDG_CONFIG_HOME/cargobike/config.yaml`): contexts, auth types (`none`, `api-key`, `exec`, `github-actions`), `ca_file`, `defaults.output`; the `http://` refusal rule (`--allow-http` override) and the precedence walk |
| `client` | `reqwest`-backed API caller: bearer per auth shape, RFC 9457 error surfacing — typed through `cargobike_api::ProblemDetails` (the wire's one error shape, G-9; the `Refused` error carries the vocabulary `code` for branching callers, a non-problem answer keeps the raw-text fallback), exit-code mapping (10 auth / 11 unreachable / 12 invalid response) |
| `ci` | GitHub Actions auto-detection: `GITHUB_REPOSITORY`/`GITHUB_SHA`/`GITHUB_RUN_ID` context struct, the OIDC request environment, the audience resolution (`--audience` > `CARGOBIKE_AUDIENCE` > `cargobike`), and the ID-token exchange (`ACTIONS_ID_TOKEN_REQUEST_URL?audience=…` with the request token as bearer) |
| `application list` (main) | `GET /api/v1/applications`: the registered applications with their F-10 availability — table `name  template  available|unavailable: reason`, or the whole body as JSON/YAML |
| `render` | Output rendering: table rows (`metadata.id`, `spec.application`, `spec.version`, `status.phase`) or full documents as JSON/YAML |
| `main` | clap wiring: global flags with env fallbacks, `context list/use`, the release verbs, `create --wait` riding the SSE watch (the create body is the api crate's `CreateReleaseRequest` serialised — the Actions context's CI facts ride its annotations), `release approve` (F-59: `--environment` required, `--step` defaults to the release's current `pending_step` read back from the document, `--decision approve|reject`, `--comment`; below the threshold prints the recorded count, the fire prints the advance, a refusal surfaces the problem detail) |
| `validate` | The offline verb (4.8, US-13): `cargobike validate [--config <path>]` parses the SERVER config + the `templates.directory` YAML, runs the shared rules + the per-application template compile (F-27a rides inside), and renders every failure as a miette diagnostic (the parse failures with line/column spans); exit 0 counts the surface, exit 1 lists the failures. `--resolve` adds F-10's STRICT half: every declared `source.path` is verified against its provider's own truth (`get_repo_path` over a PATH-LESS probe, the provider built from the config's credentials — github only today), fail-on-error: mismatch, provider error, or an unbuilt transport is a failure (the server boot's fail-closed-unavailable is the twin) |
| `watch` | The SSE watch (US-4/F-102): `release watch [--until <env>] [--timeout <cap>]` and `create --wait` stream the event log via `reqwest-eventsource` (a broken stream reconnects with `Last-Event-ID` automatically), `indicatif` (0.18 — the 0.17 line's `number_prefix` dependency is RUSTSEC-2025-0119-unmaintained) progress on a TTY / plain event lines in CI, and US-4's exit matrix decides the code — 0 completed (a Skipped `--until` environment counts, with a message), 1 failed, 2 canceled/superseded, 3 the `--timeout` expiry, 10/11/12 the client failures |

## Status

Phase 4 scope (4.5/4.6 complete; 4.9's CLI-half tests exist). The OIDC
exchange, the `-o` honouring, the auth/CA overrides, `--since`, and
`release retry` (`--new` included) and `release approve` (F-59)
landed (audit §5's ticked items). `cargobike validate` (4.8, US-13)
landed: the OFFLINE check — the shared registry rules
(`cargobike-core::validation`) and the template compiler
(`cargobike-core::template::compile`) over the local config +
templates directory, every failure collected in one pass and rendered
as miette diagnostics (parse failures carry the file's line/column).
The strict `--resolve` mode landed (F-10): the offline pass plus every
declared `source.path` verified against its provider's own truth —
the github provider is built from the config's credentials (the
provider crate joined the CLI's deps; no database, G-10 holds) and
probed PATH-LESS (a probe carrying the label short-circuits to itself
and verifies nothing). Fail-on-error: a mismatch, a provider error,
or a provider with no built transport is a validation failure — the
operator's pre-flight, unlike the server boot's
fail-closed-unavailable.

## Usage

```bash
# Configure a context (file layout in §9.7).
cargobike context list
cargobike context use production

# The application registry (F-106/F-10): names, templates, and the
# verified-path availability (an unavailable app prints its reason).
cargobike application list

# The release lifecycle.
cargobike release create my-service 1.2.3
cargobike release create my-service 1.2.3
# inside GitHub Actions the create body additionally carries the CI
# facts as UNTRUSTED annotations (ci.repository/ci.sha/ci.run-id;
# the server's verified token claims stay the authority)
cargobike release create my-service 1.2.3 --wait --timeout 30m # the SSE watch to terminal (exit 0/1/2/3)
cargobike release watch <id> --until preview --timeout 30m     # streams the event log; the environment's
                                             # terminal phase ends it (Skipped = exit 0), the
                                             # CLI-side --timeout ends it with exit 3
cargobike release list -a my-service --phase PendingApproval --limit 50
cargobike validate                           # the offline check: the registry rules +
                                             #  every application's template compile
                                             #  (--config defaults: CARGOBIKE_SERVER_CONFIG,
                                             #   ./cargobike.yaml, /etc/cargobike/config.yaml)
cargobike validate --resolve                 # F-10's strict half on top: every declared
                                             #  source.path verified against its provider
                                             #  (needs credentials + the network; fail-on-error)
cargobike release list --since 24h          # updated at-or-after; RFC 3339 also fine
                                             # (list walks the cursor: --limit is the
                                             #  page size, not the listing's cap)
cargobike release get 0192f0d0-...
cargobike release approve 0192f0d0-... --environment preview
                                              # the pending step read from the
                                              #  document; --step/--decision/--comment
                                              #  override (approve|reject)
cargobike release cancel 0192f0d0-...
cargobike release retry 0192f0d0-...          # fork from the last failure (same ID)
cargobike release retry 0192f0d0-... --new    # a fresh row carrying retried_from
cargobike release delete 0192f0d0-...

# Output control.
cargobike release get 0192f0d0-... --events  # + the event log: the table adds
                                             # sequence/at/kind/environment/reason rows,
                                             # JSON/YAML wrap as {release, events}
cargobike release get 0192f0d0-... -o json
cargobike release list -o yaml

# CI: no config file needed (auth: github-actions auto-detected).
CARGOBIKE_URL=https://cargobike.example.com cargobike release create my-service 1.2.3

# CI: force the Actions auth + the audience (the detection covers most runs).
CARGOBIKE_URL=https://cargobike.example.com \
  cargobike --auth github-actions --audience my-cargobike release create my-service 1.2.3

# Development against localhost: plain http is allowed only there.
cargobike --url http://localhost:8080 release list

# GHES / private CA: the bundle path (`~` expands against HOME).
cargobike --ca-file ~/certs/ghes-root.pem release list

# API-key auth outside a config file: the key material from _FILE (preferred)
# or the plain env.
CARGOBIKE_API_KEY_FILE=~/secrets/cb.key CARGOBIKE_URL=https://cb.internal \
  cargobike --auth api-key release list
```

Exit codes (US-4 vocabulary): `0` completed, `1` failed release, `2` canceled
or superseded, `3` timed out (`--timeout`), `10` authentication failed,
`11` server unreachable, `12` invalid response / refused call, `1` bad local
config (the load path could not resolve).

## Tests

```bash
cargo test -p cargobike-cli
```

- `tests/cli_server.rs`: client verbs against a wiremock server, plus the
 binary's end-to-end via `assert_cmd` (rendered rows, exit codes 10/11/12,
 the `-o`/env-format rendering, and the full Actions-OIDC exchange path).
- Unit tests per module (config precedence, URL refusals, auth shapes +
 overrides, tilde expansion, exec token contract, CI detection + the exchange).
[`AGENTS.md`](AGENTS.md) holds the contribution rules.
