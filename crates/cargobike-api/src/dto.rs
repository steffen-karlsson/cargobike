//! The create-release request (§12's `POST /api/v1/releases` body,
//! F-84/F-95/F-109): the ONE shape both processes hold — the server
//! parses it (with the canonical refusals), the CLI serialises it.
//!
//! The wire: `{ application, version, annotations?, sha? }` — the
//! annotations are a FLAT STRING MAP (F-84's untrusted half: they
//! land verbatim in `metadata.annotations`, nothing derives facts
//! from them); the optional `sha` is an API-key create's provenance
//! (F-95: a token's own VERIFIED claim always wins over the body's).
//! Unknown fields are ignored (today's wire tolerance).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::codes;
use crate::problem::ProblemDetails;

/// The create-release request body (§12; the CLI's send side and the
/// server's parse side share it — §16's ordering rule 12).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateReleaseRequest {
    /// The application's registry name.
    pub application: String,
    /// The release's version (opaque; the scheme orders it).
    pub version: String,
    /// The caller-supplied annotations (F-84: a flat string map,
    /// stored verbatim, never trusted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<BTreeMap<String, String>>,
    /// An API-key create's provenance SHA (F-95: verified against the
    /// provider's tag object; a token's own claim always wins).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha: Option<String>,
}

/// Why a create body refused — the canonical cases, each carrying the
/// problem it becomes (the refusal texts are pinned by the server's
/// E2Es; this enum is their single home).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CreateRequestProblem {
    /// The `application` field is absent (or not a string).
    ApplicationMissing,
    /// The `version` field is absent (or not a string).
    VersionMissing,
    /// `annotations` is present but not a map.
    AnnotationsNotAMap,
    /// An annotation's value is not a string (F-84: the shape is a
    /// flat STRING map; the variant carries the annotation's name).
    AnnotationNotString(String),
}

impl CreateRequestProblem {
    /// The refusal's HTTP status (every case is a 400).
    pub fn status(&self) -> u16 {
        400
    }

    /// The refusal's vocabulary code (§10.2).
    pub fn code(&self) -> &'static str {
        match self {
            Self::ApplicationMissing | Self::VersionMissing => codes::INVALID_REQUEST,
            Self::AnnotationsNotAMap | Self::AnnotationNotString(_) => codes::INVALID_REQUEST,
        }
    }

    /// The refusal's kebab-case slug (`type`'s tail).
    pub fn slug(&self) -> &'static str {
        match self {
            Self::ApplicationMissing | Self::VersionMissing => "field-required",
            Self::AnnotationsNotAMap | Self::AnnotationNotString(_) => "field-invalid",
        }
    }

    /// The refusal's human detail.
    pub fn detail(&self) -> String {
        match self {
            Self::ApplicationMissing => "The field `application` is required.".to_owned(),
            Self::VersionMissing => "The field `version` is required.".to_owned(),
            Self::AnnotationsNotAMap => {
                "The field `annotations` must be a flat string map.".to_owned()
            }
            Self::AnnotationNotString(name) => format!(
                "The annotation `{name}` must be a string (a flat string map; \
                 structured values are not annotations)."
            ),
        }
    }

    /// The problem document the refusal serves.
    pub fn problem_details(&self) -> ProblemDetails {
        ProblemDetails::new(self.status(), self.code(), self.slug(), self.detail())
    }
}

impl CreateReleaseRequest {
    /// Parses the served wire (the server's side): the canonical
    /// refusals in [`CreateRequestProblem`], unknown fields ignored.
    pub fn parse(body: &serde_json::Value) -> Result<Self, CreateRequestProblem> {
        let application = body
            .get("application")
            .and_then(serde_json::Value::as_str)
            .ok_or(CreateRequestProblem::ApplicationMissing)?
            .to_owned();
        let version = body
            .get("version")
            .and_then(serde_json::Value::as_str)
            .ok_or(CreateRequestProblem::VersionMissing)?
            .to_owned();
        let annotations = match body.get("annotations") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::Object(map)) => {
                let mut parsed = BTreeMap::new();
                for (name, value) in map {
                    let Some(text) = value.as_str() else {
                        return Err(CreateRequestProblem::AnnotationNotString(name.clone()));
                    };
                    parsed.insert(name.clone(), text.to_owned());
                }
                Some(parsed)
            }
            Some(_) => return Err(CreateRequestProblem::AnnotationsNotAMap),
        };
        let sha = body
            .get("sha")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        Ok(Self {
            application,
            version,
            annotations,
            sha,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The happy path: every field, the round-trip both directions.
    #[test]
    fn test_parse_and_round_trip_the_full_body() {
        let body = serde_json::json!({
            "application": "my-service",
            "version": "1.2.3",
            "annotations": { "ci": "github-actions", "ci.run-id": "42" },
            "sha": "deadbeef",
            "unknown": "ignored (today's wire tolerance)",
        });
        let request = CreateReleaseRequest::parse(&body).expect("the full body parses");
        assert_eq!(request.application, "my-service");
        assert_eq!(request.version, "1.2.3");
        assert_eq!(
            request
                .annotations
                .as_ref()
                .and_then(|a| a.get("ci.run-id")),
            Some(&"42".to_owned())
        );
        assert_eq!(request.sha.as_deref(), Some("deadbeef"));
        // The send side: the serialised keys are the wire's own names.
        let wire = serde_json::to_value(&request).expect("serialise");
        assert_eq!(wire["application"], "my-service");
        assert_eq!(wire["version"], "1.2.3");
        assert_eq!(wire["annotations"]["ci"], "github-actions");
        assert_eq!(wire["sha"], "deadbeef");
        let back = CreateReleaseRequest::parse(&wire).expect("the round trip");
        assert_eq!(back, request);
    }

    /// The CLI's minimal send: no annotations key at all (the
    /// `skip_serializing_if` keeps the wire's optional fields absent).
    #[test]
    fn test_minimal_send_omits_the_optionals() {
        let request = CreateReleaseRequest {
            application: "my-service".to_owned(),
            version: "1.2.3".to_owned(),
            annotations: None,
            sha: None,
        };
        let wire = serde_json::to_value(&request).expect("serialise");
        assert!(wire.get("annotations").is_none());
        assert!(wire.get("sha").is_none());
        assert_eq!(
            wire,
            serde_json::json!({
                "application": "my-service",
                "version": "1.2.3",
            })
        );
    }

    /// Each canonical refusal: the code, the slug, and the detail the
    /// server's E2Es pin (the structured annotation NAMES the
    /// annotation).
    #[test]
    fn test_the_canonical_refusals() {
        let missing = CreateReleaseRequest::parse(&serde_json::json!({ "version": "1" }))
            .expect_err("application is required");
        assert_eq!(missing, CreateRequestProblem::ApplicationMissing);
        let problem = missing.problem_details();
        assert_eq!(problem.code, codes::INVALID_REQUEST);
        assert_eq!(problem.status, 400);
        assert_eq!(problem.type_, "https://cargobike.dev/errors/field-required");
        assert_eq!(problem.detail, "The field `application` is required.");

        let missing = CreateReleaseRequest::parse(&serde_json::json!({
            "application": "my-service",
        }))
        .expect_err("version is required");
        assert_eq!(missing, CreateRequestProblem::VersionMissing);

        let structured = CreateReleaseRequest::parse(&serde_json::json!({
            "application": "my-service",
            "version": "1.2.3",
            "annotations": { "ci.sha": { "nested": "value" } },
        }))
        .expect_err("a structured annotation refuses");
        assert_eq!(
            structured,
            CreateRequestProblem::AnnotationNotString("ci.sha".to_owned())
        );
        let problem = structured.problem_details();
        assert_eq!(problem.code, codes::INVALID_REQUEST);
        assert!(problem.type_.ends_with("field-invalid"));
        assert!(
            problem.detail.contains("ci.sha"),
            "the refusal names the annotation: {}",
            problem.detail
        );

        let not_a_map = CreateReleaseRequest::parse(&serde_json::json!({
            "application": "my-service",
            "version": "1.2.3",
            "annotations": ["not", "a", "map"],
        }))
        .expect_err("a non-map annotations refuses");
        assert_eq!(not_a_map, CreateRequestProblem::AnnotationsNotAMap);
        assert_eq!(
            not_a_map.detail(),
            "The field `annotations` must be a flat string map."
        );
    }
}
