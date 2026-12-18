//! The RFC 9457 problem-details document (G-9, §10.2) with Cargobike's
//! `code` extension — the wire's ONLY error shape. The server
//! serialises it; the CLI (and any typed client) deserialises it.
//! One home, not a per-process hand-roll (§16's ordering rule 12).

use serde::{Deserialize, Serialize};

/// The canonical error base URL (`type`'s prefix; §10.2's example).
pub const TYPE_BASE: &str = "https://cargobike.dev/errors/";

/// An RFC 9457 problem-details document plus the `code` extension
/// (the vocabulary constant; [`crate::codes`]). Every non-2xx the
/// server serves carries this shape.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProblemDetails {
    /// The problem's canonical URI: `https://cargobike.dev/errors/`
    /// + the kebab-case slug (§10.2's example).
    #[serde(rename = "type")]
    pub type_: String,
    /// The HTTP status's canonical reason phrase (e.g. `Bad Request`).
    pub title: String,
    /// The HTTP status code (redundant with the transport status per
    /// RFC 9457's recommendation, and what §10.2's example shows).
    pub status: u16,
    /// The human explanation (the refusal's specifics).
    pub detail: String,
    /// The request's URI (the server serves the empty string today).
    pub instance: String,
    /// The vocabulary constant (§10.2's table / F-8's codes).
    pub code: String,
}

impl ProblemDetails {
    /// Builds the document from the wire's canonical inputs: the
    /// status (its canonical reason becomes `title`), the vocabulary
    /// `code`, the kebab-case `slug` (`type`'s tail), and the detail.
    pub fn new(status: u16, code: &str, slug: &str, detail: impl Into<String>) -> Self {
        Self {
            type_: format!("{TYPE_BASE}{slug}"),
            title: reason_of(status).to_owned(),
            status,
            detail: detail.into(),
            instance: String::new(),
            code: code.to_owned(),
        }
    }
}

/// The status's canonical reason phrase (the `title`; RFC 9457
/// recommends the status's reason phrase and the axum server's hand
/// built shape used `canonical_reason` — this mirrors the same
/// table without the HTTP dependency; unknown statuses degrade to
/// the bare number).
pub fn reason_of(status: u16) -> &'static str {
    match status {
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        409 => "Conflict",
        410 => "Gone",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// §10.2's example, verbatim: the builder's output IS the
    /// documented document.
    #[test]
    fn test_new_builds_the_prd_example() {
        let problem = ProblemDetails::new(
            400,
            crate::codes::FIELD_REQUIRED,
            "field-required",
            "The field `application` is required.",
        );
        assert_eq!(
            problem,
            ProblemDetails {
                type_: "https://cargobike.dev/errors/field-required".to_owned(),
                title: "Bad Request".to_owned(),
                status: 400,
                detail: "The field `application` is required.".to_owned(),
                instance: String::new(),
                code: "FieldRequired".to_owned(),
            }
        );
    }

    /// The round-trip: the serialised keys are the wire's own names
    /// (a `serde` rename, not a guess), both directions.
    #[test]
    fn test_round_trips_the_wire_shape() {
        let problem = ProblemDetails::new(
            409,
            crate::codes::STATE_CONFLICT,
            "state-conflict",
            "A failed release forks in place.",
        );
        let wire = serde_json::to_string(&problem).expect("serialise");
        assert!(wire.contains(r#""type":"https://cargobike.dev/errors/state-conflict""#));
        assert!(wire.contains(r#""code":"StateConflict""#));
        let back: ProblemDetails = serde_json::from_str(&wire).expect("deserialise");
        assert_eq!(back, problem);
    }

    /// A deserialisation from the server's actual served shape (the
    /// E2E-asserted document) — the CLI's read side.
    #[test]
    fn test_deserialises_a_served_document() {
        let served = serde_json::json!({
            "type": "https://cargobike.dev/errors/release-not-found",
            "title": "Not Found",
            "status": 404,
            "detail": "The release `x` was not found.",
            "instance": "",
            "code": "ReleaseNotFound",
        });
        let problem: ProblemDetails = serde_json::from_value(served).expect("the served shape");
        assert_eq!(problem.code, crate::codes::RELEASE_NOT_FOUND);
        assert_eq!(problem.status, 404);
    }

    /// The reason table mirrors the phrases the server's responses
    /// carry (`canonical_reason`'s values for the statuses the API
    /// serves).
    #[test]
    fn test_reason_phrases() {
        assert_eq!(reason_of(400), "Bad Request");
        assert_eq!(reason_of(401), "Unauthorized");
        assert_eq!(reason_of(403), "Forbidden");
        assert_eq!(reason_of(404), "Not Found");
        assert_eq!(reason_of(409), "Conflict");
        assert_eq!(reason_of(500), "Internal Server Error");
        assert_eq!(reason_of(503), "Service Unavailable");
        assert_eq!(reason_of(599), "Error");
    }
}
