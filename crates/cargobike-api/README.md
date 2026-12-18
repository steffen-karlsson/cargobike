# cargobike-api

_Shared DTOs, the OpenAPI surface, and the typed client (planned)._

## Purpose

`cargobike-api` is intended to be the single source of truth for the shapes
that cross the server/CLI boundary (PRD §11.2, §16 ordering rule 12):

- request/response DTOs (`cargobike-api::dto`), reused by the server's axum
 handlers and the CLI's typed client,
- the OpenAPI surface definitions (with `utoipa`),
- a typed HTTP client wrapper so the CLI calls the API with compile-checked
 shapes instead of hand-rolled JSON pointers.

Keeping DTOs here prevents the "defined independently in the server and the
CLI" drift the PRD calls out as a duplication risk (§16, task 2.0a).

Must **not** depend on: `sqlx`, `dbos`, `wasmtime` (PRD A.14). The reqwest
client side sits behind a cargo feature.

## Status

Batches 1–2 have landed (audit §12): the error-code vocabulary
(`codes` — §10.2's HTTP table plus F-8's release codes re-exported
from core, the engine's own writes), the RFC 9457 problem document
(`ProblemDetails` — G-9's `{type, title, status, detail, instance,
code}` shape, the server serialising it and the CLI parsing it
typed), and `CreateReleaseRequest` (`dto` — the create body's ONE
shape: the parse with its canonical refusals on the server's side,
the serialisation on the CLI's). The remaining shapes move
one-batch-per-need (the §16 rule-12 test: a shape is ready when a
second process parses it): the release document bundle,
`whoami`/`clientconfig`, the OpenAPI surface, the typed client —
tracked in [`docs/TODO-phase-audit.md`](../../docs/TODO-phase-audit.md) §12.

## Usage

The vocabulary and the problem document (both directions — the
server builds, any client reads):

```rust
use cargobike_api::codes;
use cargobike_api::ProblemDetails;

// The server's refusal (its `IntoResponse` serialises this).
let problem = ProblemDetails::new(
    404,
    codes::RELEASE_NOT_FOUND,
    "release-not-found",
    "The release `x` was not found.",
);
assert_eq!(problem.code, "ReleaseNotFound");

// The CLI's read side.
let served = r#"{
    "type": "https://cargobike.dev/errors/release-not-found",
    "title": "Not Found",
    "status": 404,
    "detail": "The release `x` was not found.",
    "instance": "",
    "code": "ReleaseNotFound"
}"#;
let parsed: ProblemDetails = serde_json::from_str(served).expect("the wire shape");
assert_eq!(parsed.code, codes::RELEASE_NOT_FOUND);
```

## Tests

```bash
cargo test -p cargobike-api
```

Once the first DTOs land: serde round-trip tests per DTO, fixture-based tests
asserting the *served* documents (server tests' actual JSON) and the *accepted*
bodies match, and an OpenAPI snapshot test. See [`AGENTS.md`](AGENTS.md).
