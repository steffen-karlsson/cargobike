//! The error-code vocabulary: ONE home for every code that crosses
//! the API boundary (PRD §10.2's HTTP table + F-8's release-level
//! codes, the latter re-exported from core — the engine writes them
//! into release documents, so core owns the constant and this module
//! is the single importable vocabulary).
//!
//! The codes are `PascalCase` values (the PRD's §10.2 table; the
//! naming conventions' error-code shape). A constant moves here the
//! moment a SECOND process needs it — the server and the CLI must
//! never hold parallel copies (§16's ordering rule 12: the shapes
//! that cross the boundary live in `cargobike-api`).

/// Malformed or invalid request (400, §10.2).
pub const INVALID_REQUEST: &str = "InvalidRequest";
/// A required field is missing (400, §10.2).
pub const FIELD_REQUIRED: &str = "FieldRequired";
/// A field has an invalid value (400, §10.2).
pub const FIELD_INVALID: &str = "FieldInvalid";
/// No auth token provided (401, §10.2).
pub const MISSING_TOKEN: &str = "MissingToken";
/// Token validation failed (401, §10.2).
pub const INVALID_TOKEN: &str = "InvalidToken";
/// Token has expired (401, §10.2).
pub const TOKEN_EXPIRED: &str = "TokenExpired";
/// Permission denied (403, §10.2).
pub const FORBIDDEN_RESOURCE: &str = "ForbiddenResource";
/// Application not in registry (404, §10.2).
pub const APPLICATION_NOT_FOUND: &str = "ApplicationNotFound";
/// Release ID not found (404, §10.2).
pub const RELEASE_NOT_FOUND: &str = "ReleaseNotFound";
/// Pipeline template not found (404, §10.2).
pub const TEMPLATE_NOT_FOUND: &str = "TemplateNotFound";
/// Step type not in registry (400, §10.2).
pub const STEP_TYPE_NOT_FOUND: &str = "StepTypeNotFound";
/// Request conflicts with current state (409, §10.2).
pub const STATE_CONFLICT: &str = "StateConflict";
/// CR was not merged (409, §10.2).
pub const MERGE_NOT_VERIFIED: &str = "MergeNotVerified";
/// Release for this app+version is already active (409, §10.2 — only
/// for `retry --new` on a non-terminal release).
pub const DUPLICATE_RELEASE: &str = "DuplicateRelease";
/// Caller does not satisfy the approvers policy (403, §10.2).
pub const APPROVAL_FORBIDDEN: &str = "ApprovalForbidden";
// `VersionNotVerified` (400), `ChangeRequestModified` (409), and
// `ConcurrencyRejected` (409) appear in BOTH tables by design —
// §10.2 reuses F-8's codes — so CORE owns the constants (the engine
// writes them into release documents) and the re-export below is the
// boundary's single home.
/// Unexpected server error (500, §10.2).
pub const INTERNAL_ERROR: &str = "InternalError";
/// The webhook's signature or delivery did not verify (the receiver's
/// fail-closed refusal; not in §10.2's table — an implementation
/// code the wire has carried since Phase 5.1).
pub const WEBHOOK_UNTRUSTED: &str = "WebhookUntrusted";
/// The application's provider is not in the registry (an
/// implementation code the create path has carried since Phase 2).
pub const PROVIDER_NOT_FOUND: &str = "ProviderNotFound";

// The shared codes (§10.2 = F-8) and the release-level codes (F-8:
// `status.error.code` when a release has failed) — the ENGINE writes
// them, so core owns the constants; this module is the boundary's
// single vocabulary.
pub use cargobike_core::error::{
    APPROVAL_REJECTED, APPROVAL_TIMEOUT, CHANGE_REQUEST_MODIFIED, CONCURRENCY_REJECTED,
    MERGE_TIMEOUT, STEP_FAILED, VERSION_NOT_VERIFIED,
};

#[cfg(test)]
mod tests {
    use super::*;

    /// §10.2's example, verbatim: the wire's canonical shape. The
    /// round-trip keeps the keys snake_case-natural (they are their
    /// own names) and the `type` URL's slug kebab-case.
    #[test]
    fn test_vocabulary_values_match_the_prd_table() {
        assert_eq!(INVALID_REQUEST, "InvalidRequest");
        assert_eq!(FIELD_REQUIRED, "FieldRequired");
        assert_eq!(FIELD_INVALID, "FieldInvalid");
        assert_eq!(MISSING_TOKEN, "MissingToken");
        assert_eq!(INVALID_TOKEN, "InvalidToken");
        assert_eq!(TOKEN_EXPIRED, "TokenExpired");
        assert_eq!(FORBIDDEN_RESOURCE, "ForbiddenResource");
        assert_eq!(APPLICATION_NOT_FOUND, "ApplicationNotFound");
        assert_eq!(RELEASE_NOT_FOUND, "ReleaseNotFound");
        assert_eq!(TEMPLATE_NOT_FOUND, "TemplateNotFound");
        assert_eq!(STEP_TYPE_NOT_FOUND, "StepTypeNotFound");
        assert_eq!(STATE_CONFLICT, "StateConflict");
        assert_eq!(MERGE_NOT_VERIFIED, "MergeNotVerified");
        assert_eq!(DUPLICATE_RELEASE, "DuplicateRelease");
        assert_eq!(APPROVAL_FORBIDDEN, "ApprovalForbidden");
        assert_eq!(INTERNAL_ERROR, "InternalError");
        assert_eq!(WEBHOOK_UNTRUSTED, "WebhookUntrusted");
        assert_eq!(PROVIDER_NOT_FOUND, "ProviderNotFound");
    }

    /// The re-exports ARE core's constants — the vocabulary is one
    /// home, not a fork — and the shared codes match F-8's values.
    #[test]
    fn test_release_level_codes_reexport_core() {
        assert_eq!(STEP_FAILED, cargobike_core::error::STEP_FAILED);
        assert_eq!(MERGE_TIMEOUT, cargobike_core::error::MERGE_TIMEOUT);
        assert_eq!(APPROVAL_REJECTED, cargobike_core::error::APPROVAL_REJECTED);
        assert_eq!(APPROVAL_TIMEOUT, cargobike_core::error::APPROVAL_TIMEOUT);
        // §10.2 = F-8: the shared codes.
        assert_eq!(VERSION_NOT_VERIFIED, "VersionNotVerified");
        assert_eq!(CONCURRENCY_REJECTED, "ConcurrencyRejected");
        assert_eq!(CHANGE_REQUEST_MODIFIED, "ChangeRequestModified");
    }
}
