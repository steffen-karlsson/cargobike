//! Authenticated release-lifecycle integration test: in-process
//! server on an ephemeral port; API-key auth, the idempotent create,
//! the registry authorization rules, problem documents, and (since the
//! engine hosts in-process) a real release driven over the mock
//! provider: create, duplicate, list, cancel with its cleanup,
//! terminal-only delete. Requires `CARGOBIKE_TEST_DATABASE_URL`.

use argon2::password_hash::PasswordHasher as _;
use std::net::SocketAddr;
use std::sync::Arc;

/// The release's template: edit + change request + the merge wait
/// (the release STALLS on the provider's open CR — a reliable
/// cancel target with no phase-five dependencies).
const TEMPLATE: &str = r#"
name: service
version: "1"
inputs: {}
environment_inputs:
  repo: { type: repo }
  edits: { type: edits }
environments:
  - name: preview
    steps:
      - id: edit
        uses: builtin/commit-files@1
      - id: cr
        uses: builtin/change-request@1
        with:
          branch: ${{ steps.edit.outputs.branch }}
      - wait: merge
        timeout: 1h
        on_modified: fail
        on_timeout: fail
"#;

/// Boot every crate... scratch/Port info here.
#[allow(clippy::print_stderr, clippy::expect_used)]
async fn test_server() -> Option<(String, Arc<cargobike_engine::mock::MockProvider>, String)> {
    let url = cargobike_testsupport::database_url().await?;
    // The shared fixture DB's leftovers: lease rows outlive their
    // releases (a supersede guard cannot read a deleted holder's
    // version), so this run's applications start with clean rows. A
    // not-yet-migrated throwaway container reads as "nothing to wipe".
    cargobike_testsupport::wipe_fixture_rows(
        &url,
        &[
            "my-service",
            "keyed-service",
            "paused-service",
            "env-paused-service",
            "bare-service",
            "approval-service",
            "self-approval-service",
        ],
    )
    .await
    .expect("the fixture rows wipe");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("local addr").port();
    let presented = "cbk_test_plain_secret";

    // Generate the argon2id hash the config will carry for the test key .
    // A fixed salt is fine for a test fixture; rust production hashing
    // goes through `cargobike-server hash-api-key` .
    let salt = argon2::password_hash::SaltString::encode_b64(b"cb-test-salt-16-x").expect("salt");
    let hash = argon2::Argon2::default()
        .hash_password(presented.as_bytes(), &salt)
        .expect("hash the presented key")
        .to_string();
    // The approver keys' presented material — DISTINCT digests, or
    // the server's hash lookup merges both names into one principal.
    let approver_presented = "cbk_test_approver_secret";
    let approver_hash = argon2::Argon2::default()
        .hash_password(approver_presented.as_bytes(), &salt)
        .expect("hash the approver key")
        .to_string();
    let second_presented = "cbk_test_second_secret";
    let second_hash = argon2::Argon2::default()
        .hash_password(second_presented.as_bytes(), &salt)
        .expect("hash the second approver key")
        .to_string();

    // A key with NO read grant (the snapshot endpoint's 403).
    let narrow_presented = "cbk_test_narrow_secret";
    let narrow_hash = argon2::Argon2::default()
        .hash_password(narrow_presented.as_bytes(), &salt)
        .expect("hash the narrow key")
        .to_string();

    let dir = std::env::temp_dir();
    let scratch = dir
        .join(format!("cb-authed-mock-{port}"))
        .to_string_lossy()
        .to_string();
    let mock = Arc::new(cargobike_engine::mock::MockProvider::at(&scratch));
    let mut providers = cargobike_core::registry::ProviderRegistry::new();
    providers.insert(
        "github",
        mock.clone() as Arc<dyn cargobike_core::provider::Provider>,
    );

    // A local template dir (the workspace's canonical template carries
    // a production environment this fixture has no use for).
    let templates_dir = dir.join(format!("cb-authed-templates-{port}"));
    let _ = std::fs::create_dir_all(&templates_dir);
    std::fs::write(templates_dir.join("service.yaml"), TEMPLATE).expect("write template");
    /// The approval-wait template: the release parks on the human
    /// gate after the CR opens (Phase 5.5's endpoint target).
    const APPROVAL_TEMPLATE: &str = r#"
name: approval-service
version: "1"
inputs: {}
environment_inputs:
  repo: { type: repo }
  edits: { type: edits }
environments:
  - name: preview
    steps:
      - id: edit
        uses: builtin/commit-files@1
      - id: cr
        uses: builtin/change-request@1
        with:
          branch: ${{ steps.edit.outputs.branch }}
      - id: approval-gate
        wait: approval
        timeout: 1h
        on_timeout: fail
"#;
    std::fs::write(
        templates_dir.join("approval-service.yaml"),
        APPROVAL_TEMPLATE,
    )
    .expect("write the approval template");
    let templates_display = templates_dir.display().to_string();

    let config_path = dir.join(format!("cb-authed-test-{port}.yaml"));
    std::fs::write(
        &config_path,
        format!(
            "server:\n  listen: \"127.0.0.1:{port}\"\n  public_url: http://127.0.0.1:{port}\n\n\
             database:\n  url: \"{url}\"\n  dbos_schema: \"cbtest-{port}\"\n\n\
             leader_election:\n  enabled: false\n\n\
             templates:\n  directory: {templates_display}\n\n\
             auth:\n  api_keys:\n    - name: test-key\n      hash: \"{hash}\"\n      grants: [release:create, release:read, release:cancel, release:delete, release:approve]\n    - name: approver-key\n      hash: \"{approver_hash}\"\n      grants: [release:read, release:approve]\n    - name: second-approver-key\n      hash: \"{second_hash}\"\n      grants: [release:read, release:approve]\n    - name: narrow-key\n      hash: \"{narrow_hash}\"\n      grants: [release:create]\n\n\
             applications:\n  - name: my-service\n    source:\n      provider: github\n      id: \"123456\"\n    template: service@1\n    releasers:\n      - api_key: test-key\n    environments:\n      preview:\n        repo:\n          provider: github\n          id: \"42\"\n        edits:\n          - file: apps/stage/manifest.yaml\n            field: image.tag\n  - name: keyed-service\n    source:\n      provider: github\n      id: \"654321\"\n    template: service@1\n    releasers:\n      - api_key: test-key\n    environments:\n      preview:\n        repo:\n          provider: github\n          id: \"42\"\n        edits:\n          - file: apps/stage/manifest.yaml\n            field: image.tag\n        change_request:\n          title: \"The keyed release {{version}}\"\n          labels: [keyed]\n          draft: true\n  - name: approval-service\n    source:\n      provider: github\n      id: \"222333\"\n    template: approval-service@1\n    releasers:\n      - api_key: test-key\n    environments:\n      preview:\n        repo:\n          provider: github\n          id: \"42\"\n        edits:\n          - file: apps/stage/manifest.yaml\n            field: image.tag\n        approval:\n          required: 2\n          allow_machine_approvers: true\n          approvers:\n            - api_key: approver-key\n            - api_key: second-approver-key\n  - name: self-approval-service\n    source:\n      provider: github\n      id: \"444555\"\n    template: approval-service@1\n    releasers:\n      - api_key: test-key\n    environments:\n      preview:\n        repo:\n          provider: github\n          id: \"42\"\n        edits:\n          - file: apps/stage/manifest.yaml\n            field: image.tag\n        approval:\n          required: 1\n          allow_machine_approvers: true\n          approvers:\n            - api_key: test-key\n  - name: bare-service\n    source:\n      provider: github\n      id: \"777888\"\n    template: service@1\n    releasers:\n      - api_key: test-key\n    environments:\n      preview:\n        edits:\n          - file: apps/stage/manifest.yaml\n            field: image.tag\n  - name: paused-service\n    paused:\n      reason: freezing deploys for the audit\n    source:\n      provider: github\n      id: \"111222\"\n    template: service@1\n    releasers:\n      - api_key: test-key\n    environments:\n      preview:\n        repo:\n          provider: github\n          id: \"42\"\n        edits:\n          - file: apps/stage/manifest.yaml\n            field: image.tag\n  - name: env-paused-service\n    source:\n      provider: github\n      id: \"333444\"\n    template: service@1\n    releasers:\n      - api_key: test-key\n    environments:\n      preview:\n        paused:\n          reason: the canary burn\n        repo:\n          provider: github\n          id: \"42\"\n        edits:\n          - file: apps/stage/manifest.yaml\n            field: image.tag\n"
        ),
    )
    .expect("write the test config");

    let boot = cargobike_server::boot(Some(&config_path), Some(providers)).await;
    let Ok((router, _state)) = boot else {
        // The reason prints: a skip that hides a boot regression is a
        // silent test loss (the "don't mistake a skip for a pass"
        // rule's harness half).
        let failure = match boot {
            Err(failure) => failure.to_string(),
            Ok(_) => unreachable!(),
        };
        eprintln!("skipping: server boot failed: {failure}");
        return None;
    };
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    Some((format!("http://127.0.0.1:{port}"), mock, scratch))
}

#[allow(clippy::print_stderr, clippy::expect_used)]
#[tokio::test(flavor = "current_thread")]
async fn test_authed_release_lifecycle() {
    let Some((base, mock, _scratch)) = test_server().await else {
        return;
    };

    let client = reqwest::Client::new();
    let auth_header = ("Authorization", "Bearer cbk_test_plain_secret".to_owned());

    // No header: 401 `MissingToken` (the no body).
    let response = client
        .post(format!("{base}/api/v1/releases"))
        .send()
        .await
        .expect("http");
    assert_eq!(response.status(), reqwest::StatusCode::UNAUTHORIZED);
    let body: serde_json::Value = response.json().await.expect("problem body");
    assert_eq!(body["code"], "MissingToken");

    // A wrong credential: 401 `InvalidToken`.
    let response = client
        .post(format!("{base}/api/v1/releases"))
        .header("Authorization", "Bearer cbk_no_such_key")
        .send()
        .await
        .expect("http");
    assert_eq!(response.status(), reqwest::StatusCode::UNAUTHORIZED);
    let body: serde_json::Value = response.json().await.expect("problem body");
    assert_eq!(body["code"], "InvalidToken");

    // Unique-per-run versions keep the test re-runnable against a shared
    // fixture database: stale active rows from earlier runs stay untouched.
    let run_tag = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_micros();
    let version_a = format!("1.2.{run_tag}");
    // The create body carries the UNTRUSTED annotations (F-84): the
    // CLI's CI facts ride here; the server stores them verbatim in
    // `metadata.annotations` and derives nothing from them.
    let create = |client: &reqwest::Client, version: &str| -> reqwest::RequestBuilder {
        client
            .post(format!("{base}/api/v1/releases"))
            .header(auth_header.0, auth_header.1.clone())
            .json(&serde_json::json!({
                "application": "my-service",
                "version": version,
                "annotations": {
                    "ci": "github-actions",
                    "ci.run-id": "42",
                }
            }))
    };
    let response = create(&client, &version_a).send().await.expect("http");
    assert_eq!(response.status(), reqwest::StatusCode::ACCEPTED);
    let location = response
        .headers()
        .get("Location")
        .and_then(|v| v.to_str().ok())
        .expect("Location")
        .to_owned();
    let document: serde_json::Value = response.json().await.expect("release json");
    let id = document["metadata"]["id"].as_str().expect("id").to_owned();
    assert!(location.ends_with(&id));
    // F-84: the annotations roundtrip verbatim as `metadata.annotations`
    // — the only thing a caller-supplied body value can become.
    assert_eq!(
        document["metadata"]["annotations"],
        serde_json::json!({ "ci": "github-actions", "ci.run-id": "42" }),
        "the annotations land verbatim: {document}"
    );
    // And they are UNTRUSTED: a structured value is not an annotation —
    // the create refuses with 400 naming the annotation (a flat string
    // map is the whole shape).
    let structured = client
        .post(format!("{base}/api/v1/releases"))
        .header(auth_header.0, auth_header.1.clone())
        .json(&serde_json::json!({
            "application": "my-service",
            "version": format!("9.9.{run_tag}"),
            "annotations": { "ci.sha": { "nested": "value" } }
        }))
        .send()
        .await
        .expect("http");
    assert_eq!(structured.status(), reqwest::StatusCode::BAD_REQUEST);
    let structured_body: serde_json::Value = structured.json().await.expect("problem body");
    assert_eq!(structured_body["code"], "InvalidRequest");
    assert!(
        structured_body["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("ci.sha")),
        "the refusal names the annotation: {structured_body}"
    );

    // F-105: the pinned snapshot — the resolved template and the
    // registry's inputs, persisted at create and served verbatim.
    // The identity fields tie the snapshot to THIS release; the step
    // type versions are the interpreter's pinning; the content hash is
    // the canonical sha256 over the served body.
    let response = client
        .get(format!("{base}/api/v1/releases/{id}/snapshot"))
        .header(auth_header.0, auth_header.1.clone())
        .send()
        .await
        .expect("http");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let served: serde_json::Value = response.json().await.expect("snapshot json");
    assert_eq!(
        served["template"]["name"], "service",
        "the snapshot: {served}"
    );
    assert_eq!(served["template"]["version"], "1");
    assert_eq!(served["release"]["id"], id);
    assert_eq!(served["release"]["application"], "my-service");
    assert_eq!(served["release"]["version"], version_a);
    assert!(
        served["content_hash"]
            .as_str()
            .is_some_and(|hash| hash.starts_with("sha256:")),
        "the content hash is the canonical digest: {served}"
    );
    assert!(
        served["step_type_versions"]
            .as_object()
            .is_some_and(|versions| versions.contains_key("builtin/commit-files")),
        "the snapshot pins the template's step types: {served}"
    );
    // The grant guard: reading the snapshot is `release:read` too.
    let refused = client
        .get(format!("{base}/api/v1/releases/{id}/snapshot"))
        .header("Authorization", "Bearer cbk_test_narrow_secret")
        .send()
        .await
        .expect("http");
    assert_eq!(refused.status(), reqwest::StatusCode::FORBIDDEN);
    let refused_body: serde_json::Value = refused.json().await.expect("problem body");
    assert_eq!(refused_body["code"], "ForbiddenResource");
    // An unknown release: 404 with the vocabulary.
    let missing = uuid::Uuid::new_v4();
    let response = client
        .get(format!("{base}/api/v1/releases/{missing}/snapshot"))
        .header(auth_header.0, auth_header.1.clone())
        .send()
        .await
        .expect("http");
    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);
    let body: serde_json::Value = response.json().await.expect("problem body");
    assert_eq!(body["code"], "ReleaseNotFound");

    // Duplicate create answers 200 with the existing release (the same
    // id); the interpreter started after the 202, so the release is
    // non-terminal while the merge wait blocks on the provider's CR.
    let duplicate = create(&client, &version_a).send().await.expect("http");
    assert_eq!(duplicate.status(), reqwest::StatusCode::OK);
    let duplicate_document: serde_json::Value = duplicate.json().await.expect("release json");
    assert_eq!(
        duplicate_document["metadata"]["id"].as_str().expect("id"),
        id,
        "the duplicate hands back the same release"
    );

    // The `Idempotency-Key` header (F-109): a fresh create with a key
    // answers 202, and a retried create with the SAME key — even with a
    // different body — converges on that release with 200 instead of
    // provisioning a second one.
    let key = format!("create-key-{run_tag}");
    let keyed = client
        .post(format!("{base}/api/v1/releases"))
        .header(auth_header.0, auth_header.1.clone())
        .header("Idempotency-Key", &key)
        .json(&serde_json::json!({ "application": "keyed-service", "version": format!("2.0.{run_tag}") }))
        .send()
        .await
        .expect("http");
    assert_eq!(keyed.status(), reqwest::StatusCode::ACCEPTED);
    let keyed_document: serde_json::Value = keyed.json().await.expect("release json");
    let keyed_id = keyed_document["metadata"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let retried = client
        .post(format!("{base}/api/v1/releases"))
        .header(auth_header.0, auth_header.1.clone())
        .header("Idempotency-Key", &key)
        .json(&serde_json::json!({ "application": "keyed-service", "version": format!("3.0.{run_tag}") }))
        .send()
        .await
        .expect("http");
    assert_eq!(retried.status(), reqwest::StatusCode::OK);
    let retried_document: serde_json::Value = retried.json().await.expect("release json");
    assert_eq!(
        retried_document["metadata"]["id"].as_str().expect("id"),
        keyed_id,
        "the key's retry converges on the first attempt's release"
    );

    // F-32a: an environment that does not supply every per-environment
    // input the template declares refuses the create at the choke
    // point — the refusal names the gap instead of a CEL resolve
    // failure surfacing mid-flight.
    let bare_create = client
        .post(format!("{base}/api/v1/releases"))
        .header(auth_header.0, auth_header.1.clone())
        .json(&serde_json::json!({ "application": "bare-service", "version": format!("6.0.{run_tag}") }))
        .send()
        .await
        .expect("http");
    assert_eq!(bare_create.status(), reqwest::StatusCode::BAD_REQUEST);
    let bare_body: serde_json::Value = bare_create.json().await.expect("problem body");
    assert_eq!(bare_body["code"], "InvalidRequest");
    assert!(
        bare_body["detail"].as_str().is_some_and(
            |detail| detail.contains("does not supply the per-environment input `repo`")
        ),
        "the refusal names the missing input: {bare_body}"
    );

    // F-142: a paused application refuses the create with 409 and a
    // problem document carrying the reason (the registry's `paused`
    // shape); a paused environment refuses the same way, naming the
    // environment.
    let paused_create = client
        .post(format!("{base}/api/v1/releases"))
        .header(auth_header.0, auth_header.1.clone())
        .json(&serde_json::json!({ "application": "paused-service", "version": format!("5.0.{run_tag}") }))
        .send()
        .await
        .expect("http");
    assert_eq!(paused_create.status(), reqwest::StatusCode::CONFLICT);
    let paused_body: serde_json::Value = paused_create.json().await.expect("problem body");
    assert_eq!(paused_body["code"], "StateConflict");
    assert!(
        paused_body["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("freezing deploys for the audit")),
        "the refusal carries the pause reason: {paused_body}"
    );
    let env_paused_create = client
        .post(format!("{base}/api/v1/releases"))
        .header(auth_header.0, auth_header.1.clone())
        .json(&serde_json::json!({ "application": "env-paused-service", "version": format!("5.0.{run_tag}") }))
        .send()
        .await
        .expect("http");
    assert_eq!(env_paused_create.status(), reqwest::StatusCode::CONFLICT);
    let env_paused_body: serde_json::Value = env_paused_create.json().await.expect("problem body");
    assert_eq!(env_paused_body["code"], "StateConflict");
    assert!(
        env_paused_body["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("preview") && detail.contains("the canary burn")),
        "the refusal names the environment and its reason: {env_paused_body}"
    );

    // whoami .
    let response = client
        .get(format!("{base}/api/v1/whoami"))
        .header(auth_header.0, auth_header.1.clone())
        .send()
        .await
        .expect("http");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body: serde_json::Value = response.json().await.expect("whoami body");
    assert_eq!(body["origin"], "test-key");
    assert_eq!(
        body["grants"],
        serde_json::json!([
            "release:create",
            "release:read",
            "release:cancel",
            "release:delete",
            "release:approve"
        ])
    );

    /// Waits until the release's first environment has recorded its
    /// change request: the cancel's cleanup targets read the release's
    /// books, so cancelling before the interpreter checkpoints its CR
    /// strands the CR open on the provider (the cleanup would have no
    /// reference to close).
    async fn wait_for_cr_recorded(
        client: &reqwest::Client,
        base: &str,
        auth_header: &(&'static str, String),
        id: &str,
    ) -> serde_json::Value {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            let document = client
                .get(format!("{base}/api/v1/releases/{id}"))
                .header(auth_header.0, auth_header.1.clone())
                .send()
                .await
                .expect("http")
                .json::<serde_json::Value>()
                .await
                .expect("the release's document");
            if document
                .pointer("/status/environments/0/change_request/number")
                .is_some_and(|number| !number.is_null())
            {
                return document;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the release {id} never recorded its change request: {document}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }

    // List with filters .
    let response = client
        .get(format!("{base}/api/v1/releases?application=my-service"))
        .header(auth_header.0, auth_header.1.clone())
        .send()
        .await
        .expect("http");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body: serde_json::Value = response.json().await.expect("list body");
    let items = body["items"].as_array().expect("items");
    let from_this_run = items
        .iter()
        .filter(|item| {
            item["spec"]["version"]
                .as_str()
                .is_some_and(|v| v.ends_with(&format!(".{run_tag}")))
        })
        .count();
    assert_eq!(
        from_this_run, 1,
        "this run's my-service release must be listed (the keyed create is keyed-service)"
    );

    // Cancel is in-flight only. The release blocks at its merge wait
    // (the CR is recorded first — the cleanup needs the reference),
    // so the cancel lands and the cleanup workflow closes the CR and
    // settles the branches.
    wait_for_cr_recorded(&client, &base, &auth_header, &id).await;
    assert_eq!(
        client
            .post(format!("{base}/api/v1/releases/{id}/cancel"))
            .header(auth_header.0, auth_header.1.clone())
            .send()
            .await
            .expect("http")
            .status(),
        reqwest::StatusCode::NO_CONTENT
    );

    // The keyed release drains FIRST: its interpreter blocks at its
    // own merge wait (a real open CR on the mock's seeded path), so
    // the cancel is deterministic — and draining it now means the
    // cleanup wait below sees BOTH releases' change requests close.
    let keyed_document = wait_for_cr_recorded(&client, &base, &auth_header, &keyed_id).await;
    // R11/F-143/F-147: the registry's change_request overrides shaped
    // the keyed CR — the title's `{version}` placeholder resolved at
    // provision, the label appended, the draft flag on. The lookup is
    // BY THE DOCUMENT'S CR NUMBER: the mock's scratch persists across
    // runs, and a leftover keyed CR from an earlier run shadowed a
    // find-by-title (seen red once in CI-shaped reruns).
    {
        let keyed_number = keyed_document
            .pointer("/status/environments/0/change_request/number")
            .and_then(serde_json::Value::as_u64)
            .expect("the keyed release's CR number");
        let state = cargobike_engine::mock::MockState::load(&mock.state_file());
        let keyed_cr = state
            .change_requests
            .values()
            .find(|summary| summary.number == keyed_number)
            .expect("the keyed CR carries the registry's title");
        assert_eq!(
            keyed_cr.title,
            format!("The keyed release 2.0.{run_tag}"),
            "the version placeholder resolved at provision time"
        );
        assert!(keyed_cr.labels.contains(&"keyed".to_owned()));
        assert!(
            keyed_cr.draft,
            "the registry's draft flag opened the CR as a draft"
        );
    }
    let keyed_cancel = client
        .post(format!("{base}/api/v1/releases/{keyed_id}/cancel"))
        .header(auth_header.0, auth_header.1.clone())
        .send()
        .await
        .expect("http");
    assert_eq!(
        keyed_cancel.status(),
        reqwest::StatusCode::NO_CONTENT,
        "the keyed release's drain: {:?}",
        keyed_cancel.text().await
    );

    // F-105/F-113: the events list — the whole arc oldest-first, the
    // `created` first and the API-cancelled `canceled` last, the hash
    // chain re-verifying from the listed rows (any edit or deletion
    // breaks it).
    let events_response = client
        .get(format!("{base}/api/v1/releases/{id}/events"))
        .header(auth_header.0, auth_header.1.clone())
        .send()
        .await
        .expect("http");
    assert_eq!(events_response.status(), reqwest::StatusCode::OK);
    let events: serde_json::Value = events_response.json().await.expect("events json");
    let items = events["items"].as_array().expect("the items");
    assert!(!items.is_empty(), "the release recorded events: {events}");
    assert_eq!(items[0]["kind"], "created", "the arc opens with the create");
    assert_eq!(
        items[0]["actor"]["subject"], "test-key",
        "the created event carries the verified caller: {}",
        items[0]["actor"]
    );
    // The cancel is the arc's close. An interpreter step already in
    // flight when the cancel landed may still record its outcome
    // AFTER the canceled event — the durable model records the step's
    // recorded outcome, not an abort — so the CR-open straggler behind
    // the cancel is commit order, not a broken arc. (Seen flaky in CI:
    // the race is real; the arc's close is the cancel's PRESENCE plus
    // the chain re-verifying over whatever straggled.)
    assert!(
        items.iter().any(|item| item["kind"] == "canceled"),
        "the arc records the API's cancel: {events}"
    );
    verify_event_chain(&id, items);
    // The cursor pages: `after` the first sequence hands the rest.
    let first_sequence = items[0]["sequence"].as_i64().expect("the sequence");
    let page = client
        .get(format!(
            "{base}/api/v1/releases/{id}/events?after={first_sequence}"
        ))
        .header(auth_header.0, auth_header.1.clone())
        .send()
        .await
        .expect("http")
        .json::<serde_json::Value>()
        .await
        .expect("events json");
    pretty_assertions::assert_eq!(
        page["items"].as_array().expect("the page").len(),
        items.len() - 1,
        "the cursor skips exactly the first: {page}"
    );

    // The cleanup's effect on the provider: the CR closed.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let state = cargobike_engine::mock::MockState::load(&mock.state_file());
        let all_closed = state
            .change_requests
            .values()
            .all(|summary| summary.state != "open");
        if all_closed {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the cleanup never closed the change requests; state {state:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    // Terminal-only delete, then not-found after.
    assert_eq!(
        client
            .delete(format!("{base}/api/v1/releases/{id}"))
            .header(auth_header.0, auth_header.1.clone())
            .send()
            .await
            .expect("http")
            .status(),
        reqwest::StatusCode::NO_CONTENT
    );
    let response = client
        .get(format!("{base}/api/v1/releases/{id}"))
        .header(auth_header.0, auth_header.1.clone())
        .send()
        .await
        .expect("http");
    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);
    let body: serde_json::Value = response.json().await.expect("problem body");
    assert_eq!(body["code"], "ReleaseNotFound");
    // The snapshot follows the row out (F-114's retention keeps the
    // EVENT log; the pinned snapshot is the row's own).
    let response = client
        .get(format!("{base}/api/v1/releases/{id}/snapshot"))
        .header(auth_header.0, auth_header.1.clone())
        .send()
        .await
        .expect("http");
    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);

    // The keyed release's row goes too — then the same key provisions
    // fresh (the key's mapping followed the row out via the cascade).
    // The row stays until the cleanup converged above: a mid-cleanup
    // delete would strand the change request open on the provider.
    assert_eq!(
        client
            .delete(format!("{base}/api/v1/releases/{keyed_id}"))
            .header(auth_header.0, auth_header.1.clone())
            .send()
            .await
            .expect("http")
            .status(),
        reqwest::StatusCode::NO_CONTENT
    );
    let fresh_after_delete = client
        .post(format!("{base}/api/v1/releases"))
        .header(auth_header.0, auth_header.1.clone())
        .header("Idempotency-Key", &key)
        .json(&serde_json::json!({ "application": "keyed-service", "version": format!("4.0.{run_tag}") }))
        .send()
        .await
        .expect("http");
    let fresh_status = fresh_after_delete.status();
    let fresh_document: serde_json::Value = fresh_after_delete.json().await.expect("release json");
    assert_eq!(
        fresh_status,
        reqwest::StatusCode::ACCEPTED,
        "a key whose release was deleted provisions fresh: {fresh_document}"
    );
    // The fresh release drains too (cancel + delete), leaving no
    // non-terminal row behind against the shared fixture DB.
    let fresh_id = fresh_document["metadata"]["id"].as_str().expect("id");
    wait_for_cr_recorded(&client, &base, &auth_header, fresh_id).await;
    // F-102 first: the SSE watch streams the event log live — opened
    // while the release still waits at its merge, the cancel's events
    // flow through, and the stream CLOSES on the terminal phase (the
    // `text()` only resolves when the server ends the response).
    let watch = client
        .get(format!("{base}/api/v1/releases/{fresh_id}/watch"))
        .header(auth_header.0, auth_header.1.clone())
        .send()
        .await
        .expect("http");
    assert_eq!(watch.status(), reqwest::StatusCode::OK);
    // F-102's reconnect half: a `Last-Event-ID` of the first sequence
    // resumes AFTER it — that stream's frames start at the second
    // event (read below, once the cancel closed both).
    let resumed = client
        .get(format!("{base}/api/v1/releases/{fresh_id}/watch"))
        .header(auth_header.0, auth_header.1.clone())
        .header("Last-Event-ID", "1")
        .send()
        .await
        .expect("http");
    let cancel = client
        .post(format!("{base}/api/v1/releases/{fresh_id}/cancel"))
        .header(auth_header.0, auth_header.1.clone())
        .send()
        .await
        .expect("http");
    assert_eq!(
        cancel.status(),
        reqwest::StatusCode::NO_CONTENT,
        "the fresh release's drain: {:?}",
        cancel.text().await
    );
    let watched = watch.text().await.expect("the watch stream ends");
    assert!(
        watched.contains("event: created"),
        "the watch streamed the backlog: {watched}"
    );
    assert!(
        watched.contains("event: canceled")
            && watched.contains(&format!(
                "id: {}",
                watched_sequence_of(&watched, "canceled")
            )),
        "the watch streamed the cancel and its SSE id: {watched}"
    );
    assert!(
        watched.contains("event: environment-change-request"),
        "the interpreter's transitions streamed: {watched}"
    );
    let resumed_body = resumed.text().await.expect("the resumed stream ends");
    assert!(
        !resumed_body.contains("id: 1\nevent: created"),
        "the resume skips the first event: {resumed_body}"
    );
    assert!(
        resumed_body.contains("event: canceled"),
        "the resume still reaches the close: {resumed_body}"
    );
    assert_eq!(
        client
            .delete(format!("{base}/api/v1/releases/{fresh_id}"))
            .header(auth_header.0, auth_header.1.clone())
            .send()
            .await
            .expect("http")
            .status(),
        reqwest::StatusCode::NO_CONTENT
    );
}

/// The SSE id of the named event in the stream (the `id:` line that
/// precedes `event: {kind}`).
#[allow(clippy::expect_used)]
fn watched_sequence_of(stream: &str, kind: &str) -> String {
    let mut id = String::new();
    for line in stream.lines() {
        if let Some(sequence) = line.strip_prefix("id: ") {
            id = sequence.to_owned();
        }
        if line == format!("event: {kind}") {
            return id;
        }
    }
    panic!("the stream never carried `{kind}`: {stream}");
}

/// Re-derives the F-113 hash chain from the listed items: the
/// sequence is contiguous, `prev` links, and each `hash` recomputes —
/// any edit or deletion breaks it.
#[allow(clippy::expect_used)]
fn verify_event_chain(release: &str, items: &[serde_json::Value]) {
    use sha2::Digest;
    let mut prev = String::new();
    for (index, item) in items.iter().enumerate() {
        assert_eq!(
            item["sequence"].as_i64(),
            Some(index as i64 + 1),
            "the per-release sequence is contiguous"
        );
        pretty_assertions::assert_eq!(item["prev"], serde_json::Value::String(prev.clone()));
        let hashed = serde_json::json!({
            "release": release,
            "sequence": item["sequence"],
            "at": item["at"],
            "actor": item["actor"],
            "kind": item["kind"],
            "reason": item["reason"],
            "data": item["data"],
        });
        let mut hasher = sha2::Sha256::new();
        hasher.update(prev.as_bytes());
        hasher.update(
            serde_json::to_string(&hashed)
                .expect("canonical")
                .as_bytes(),
        );
        let hash = hex::encode(hasher.finalize());
        pretty_assertions::assert_eq!(
            item["hash"],
            serde_json::Value::String(hash),
            "the hash verifies at {item}"
        );
        prev = item["hash"].as_str().expect("the hash").to_owned();
    }
}

/// The approvals lifecycle (F-59/F-96, Phase 5.5): a two-required
/// machine-approver gate — the endpoint's 403s (grant, policy,
/// self-approval), the 409s (wrong step, already decided, not
/// pending), the threshold (one approval does not fire; the second
/// distinct principal's does), and the reject's immediate failure with
/// the F-8 `ApprovalRejected` code. Requires
/// `CARGOBIKE_TEST_DATABASE_URL`.
#[allow(clippy::print_stderr, clippy::expect_used)]
#[tokio::test(flavor = "current_thread")]
async fn test_approval_decisions_lifecycle() {
    let Some((base, _mock, _scratch)) = test_server().await else {
        return;
    };
    let client = reqwest::Client::new();
    let creator: (String, String) = (
        "Authorization".to_owned(),
        "Bearer cbk_test_plain_secret".to_owned(),
    );
    let approver: (String, String) = (
        "Authorization".to_owned(),
        "Bearer cbk_test_approver_secret".to_owned(),
    );

    // One helper: create a release for an app and wait until its
    // preview environment parks on the approval gate.
    let park = |application: &'static str, version: String| {
        let base = base.clone();
        let client = client.clone();
        let creator = creator.clone();
        async move {
            let created = client
                .post(format!("{base}/api/v1/releases"))
                .header(&creator.0, creator.1.clone())
                .json(&serde_json::json!({
                    "application": application,
                    "version": version,
                }))
                .send()
                .await
                .expect("http");
            assert_eq!(
                created.status(),
                reqwest::StatusCode::ACCEPTED,
                "the release creates: {:?}",
                created.text().await
            );
            let body: serde_json::Value = created.json().await.expect("the release body");
            let id = body["metadata"]["id"].as_str().expect("the id").to_owned();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            loop {
                let document: serde_json::Value = client
                    .get(format!("{base}/api/v1/releases/{id}"))
                    .header(&creator.0, creator.1.clone())
                    .send()
                    .await
                    .expect("http")
                    .json()
                    .await
                    .expect("the document");
                let parked = document
                    .pointer("/status/environments/0/phase")
                    .and_then(serde_json::Value::as_str)
                    == Some("PendingApproval")
                    && document
                        .pointer("/status/environments/0/pending_step")
                        .and_then(serde_json::Value::as_str)
                        == Some("approval-gate");
                if parked {
                    return id;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "the release {id} never parked on the approval gate"
                );
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }
    };
    let submit = |header: (String, String), id: String, body: serde_json::Value| {
        let base = base.clone();
        let client = client.clone();
        async move {
            client
                .post(format!("{base}/api/v1/releases/{id}/approvals"))
                .header(&header.0, header.1)
                .json(&body)
                .send()
                .await
                .expect("http")
        }
    };
    let run_tag = std::process::id();

    // ---- The two-required gate ----
    let id = park("approval-service", format!("3.0.{run_tag}")).await;

    // The wrong step: 409 (F-20b — only the parked step accepts).
    let response = submit(
        approver.clone(),
        id.clone(),
        serde_json::json!({
            "environment": "preview",
            "step_id": "approval-9",
            "decision": "approve",
        }),
    )
    .await;
    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);

    // The creator holds `release:approve` (the grant widened for this
    // test) but is NOT an approver of this environment: 403
    // `ApprovalForbidden` (F-96).
    let response = submit(
        creator.clone(),
        id.clone(),
        serde_json::json!({
            "environment": "preview",
            "step_id": "approval-gate",
            "decision": "approve",
        }),
    )
    .await;
    assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN);
    let problem: serde_json::Value = response.json().await.expect("the problem body");
    assert_eq!(problem["code"], "ApprovalForbidden");

    // The first approval: recorded, but `required: 2` does not fire.
    let response = submit(
        approver.clone(),
        id.clone(),
        serde_json::json!({
            "environment": "preview",
            "step_id": "approval-gate",
            "decision": "approve",
        }),
    )
    .await;
    assert_eq!(response.status(), reqwest::StatusCode::ACCEPTED);
    let body: serde_json::Value = response.json().await.expect("the decision body");
    assert_eq!(body["accepted"], false, "one of two does not fire");
    assert_eq!(body["approvals"], 1);
    assert_eq!(body["required"], 2);

    // The same principal re-submits: 409 (a decision is not
    // flip-floppable, and the distinct count stays honest).
    let response = submit(
        approver.clone(),
        id.clone(),
        serde_json::json!({
            "environment": "preview",
            "step_id": "approval-gate",
            "decision": "reject",
        }),
    )
    .await;
    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);

    // The second distinct key's approval crosses the threshold: the
    // workflow wakes the parked wait and the release completes.
    let response = submit(
        (
            "Authorization".to_owned(),
            "Bearer cbk_test_second_secret".to_owned(),
        ),
        id.clone(),
        serde_json::json!({
            "environment": "preview",
            "step_id": "approval-gate",
            "decision": "approve",
        }),
    )
    .await;
    assert_eq!(
        response.status(),
        reqwest::StatusCode::ACCEPTED,
        "the duplicate-principal submission refuses: {:?}",
        response.text().await
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let document = loop {
        let document: serde_json::Value = client
            .get(format!("{base}/api/v1/releases/{id}"))
            .header(&creator.0, creator.1.clone())
            .send()
            .await
            .expect("http")
            .json()
            .await
            .expect("the document");
        let phase = document
            .pointer("/status/phase")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if phase == "Completed" {
            break document;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the release never completed on the threshold; phase {phase}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    // The decision's events rode the hash-chained log (F-111/F-113).
    let events: serde_json::Value = client
        .get(format!("{base}/api/v1/releases/{id}/events"))
        .header(&creator.0, creator.1.clone())
        .send()
        .await
        .expect("http")
        .json()
        .await
        .expect("the events");
    let kinds: Vec<&str> = events["items"]
        .as_array()
        .expect("the items")
        .iter()
        .filter_map(|event| event["kind"].as_str())
        .collect();
    assert!(
        kinds.contains(&"approval-granted"),
        "the approval's event landed: {kinds:?}"
    );
    // A submission to the COMPLETED environment: 409 (F-20b).
    let response = submit(
        approver.clone(),
        id.clone(),
        serde_json::json!({
            "environment": "preview",
            "step_id": "approval-gate",
            "decision": "approve",
        }),
    )
    .await;
    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
    // The terminal release deletes (the drain: no in-flight wait).
    let response = client
        .delete(format!("{base}/api/v1/releases/{id}"))
        .header(&creator.0, creator.1.clone())
        .send()
        .await
        .expect("http");
    assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);
    let _ = document;

    // ---- The reject path: a single reject fails the environment ----
    let id = park("approval-service", format!("3.1.{run_tag}")).await;
    let response = submit(
        approver.clone(),
        id.clone(),
        serde_json::json!({
            "environment": "preview",
            "step_id": "approval-gate",
            "decision": "reject",
            "comment": "not this one",
        }),
    )
    .await;
    assert_eq!(response.status(), reqwest::StatusCode::ACCEPTED);
    let body: serde_json::Value = response.json().await.expect("the decision body");
    assert_eq!(body["accepted"], true, "a reject fires immediately");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let document: serde_json::Value = client
            .get(format!("{base}/api/v1/releases/{id}"))
            .header(&creator.0, creator.1.clone())
            .send()
            .await
            .expect("http")
            .json()
            .await
            .expect("the document");
        let phase = document
            .pointer("/status/phase")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if phase == "Failed" {
            assert_eq!(
                document
                    .pointer("/status/error/code")
                    .and_then(serde_json::Value::as_str),
                Some("ApprovalRejected"),
                "the failure carries the F-8 vocabulary code"
            );
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the release never failed on the reject; phase {phase}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    // The terminal release deletes.
    let response = client
        .delete(format!("{base}/api/v1/releases/{id}"))
        .header(&creator.0, creator.1.clone())
        .send()
        .await
        .expect("http");
    assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);

    // ---- Self-approval: the creator may not wave its own release ----
    let id = park("self-approval-service", format!("3.2.{run_tag}")).await;
    let response = submit(
        creator.clone(),
        id.clone(),
        serde_json::json!({
            "environment": "preview",
            "step_id": "approval-gate",
            "decision": "approve",
        }),
    )
    .await;
    assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN);
    let problem: serde_json::Value = response.json().await.expect("the problem body");
    assert!(
        problem["detail"]
            .as_str()
            .expect("the detail")
            .contains("self"),
        "the refusal names the self-approval rule: {problem}"
    );
    // The parked release drains: cancel AFTER the CR is recorded
    // (fixture DB hygiene — the cleanup reads the release's books),
    // then delete.
    {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            let document: serde_json::Value = client
                .get(format!("{base}/api/v1/releases/{id}"))
                .header(&creator.0, creator.1.clone())
                .send()
                .await
                .expect("http")
                .json()
                .await
                .expect("the document");
            if document
                .pointer("/status/environments/0/change_request/number")
                .is_some_and(|number| !number.is_null())
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the CR never recorded before the drain"
            );
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }
    let response = client
        .post(format!("{base}/api/v1/releases/{id}/cancel"))
        .header(&creator.0, creator.1.clone())
        .send()
        .await
        .expect("http");
    assert_eq!(
        response.status(),
        reqwest::StatusCode::NO_CONTENT,
        "the parked release drains: {:?}",
        response.text().await
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let response = client
            .delete(format!("{base}/api/v1/releases/{id}"))
            .header(&creator.0, creator.1.clone())
            .send()
            .await
            .expect("http");
        if response.status() == reqwest::StatusCode::NO_CONTENT {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the cancelled release never drained for the delete"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}
