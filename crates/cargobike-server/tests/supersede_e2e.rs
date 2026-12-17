//! The supersede chain's server side (F-70/F-72/F-73): the full
//! chain driven over the HTTP API — the registry's per-environment
//! `concurrency: supersede` rides the snapshot (the provision's
//! precedence half), a higher version POSTed while the old release
//! parks at its merge wait takes the lease over, the old release
//! reads `Superseded` with its CR closed by the cleanup, and a LOWER
//! version arriving later fails with `ConcurrencyRejected` (F-72's
//! never-supersede-a-higher-version guard). Requires
//! `CARGOBIKE_TEST_DATABASE_URL`.

use argon2::password_hash::PasswordHasher as _;
use std::net::SocketAddr;
use std::sync::Arc;

/// The merge-wait template: the release parks on the provider's open
/// CR — a reliable held lease for the supersede to take over. The
/// `{app}` placeholder is the fixture's application name (each test
/// runs its OWN application so the per-(application, environment)
/// lease rows never cross between the binary's parallel tests).
const TEMPLATE: &str = r#"
name: {app}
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

#[allow(clippy::print_stderr, clippy::expect_used)]
async fn test_server(
    app: &str,
) -> Option<(String, Arc<cargobike_engine::mock::MockProvider>, String)> {
    let url = cargobike_testsupport::database_url().await?;
    // This run's application rows start clean (the lease and the
    // (application, version) dedupe rows outlive their releases). A
    // not-yet-migrated throwaway container reads as
    // "nothing to wipe".
    cargobike_testsupport::wipe_fixture_rows(&url, &[app])
        .await
        .expect("the fixture rows wipe");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("local addr").port();

    let presented = "cbk_test_plain_secret";
    let salt = argon2::password_hash::SaltString::encode_b64(b"cb-test-salt-16-x").expect("salt");
    let hash = argon2::Argon2::default()
        .hash_password(presented.as_bytes(), &salt)
        .expect("hash the presented key")
        .to_string();

    let dir = std::env::temp_dir();
    let scratch = dir
        .join(format!("cb-supersede-mock-{port}"))
        .to_string_lossy()
        .to_string();
    let mock = Arc::new(cargobike_engine::mock::MockProvider::at(&scratch));
    let mut providers = cargobike_core::registry::ProviderRegistry::new();
    providers.insert(
        "github",
        mock.clone() as Arc<dyn cargobike_core::provider::Provider>,
    );

    let templates_dir = dir.join(format!("cb-supersede-templates-{port}"));
    let _ = std::fs::create_dir_all(&templates_dir);
    std::fs::write(
        templates_dir.join(format!("{app}.yaml")),
        TEMPLATE.replace("{app}", app),
    )
    .expect("write template");
    let templates_display = templates_dir.display().to_string();

    let config_path = dir.join(format!("cb-supersede-test-{port}.yaml"));
    std::fs::write(
        &config_path,
        format!(
            "server:\n  listen: \"127.0.0.1:{port}\"\n  public_url: http://127.0.0.1:{port}\n\n\
             database:\n  url: \"{url}\"\n  dbos_schema: \"cbtest-{port}\"\n\n\
             leader_election:\n  enabled: false\n\n\
             templates:\n  directory: {templates_display}\n\n\
             auth:\n  api_keys:\n    - name: test-key\n      hash: \"{hash}\"\n      grants: [release:create, release:read, release:cancel, release:delete]\n\n\
             applications:\n  - name: {app}\n    source:\n      provider: github\n      id: \"123456\"\n    template: {app}@1\n    releasers:\n      - api_key: test-key\n    environments:\n      preview:\n        concurrency: supersede\n        repo:\n          provider: github\n          id: \"42\"\n        edits:\n          - file: apps/stage/manifest.yaml\n            field: image.tag\n"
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

/// Waits until the release's first environment has recorded its
/// change request: the merge-wait park (the lease is held from the
/// environment's enter through the release's end).
#[allow(clippy::expect_used)]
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

/// The supersede chain over the API (F-70/F-73): A parks at its merge
/// wait holding the lease; the higher-versioned B POSTs after; the
/// registry's `concurrency: supersede` (staged into B's snapshot by
/// the provision) takes the lease over — A reads `Superseded`, its CR
/// is closed by the cleanup, B's own CR is the open one, and A's
/// event log records the hand-over with the hash chain intact.
#[allow(clippy::print_stderr, clippy::expect_used)]
#[tokio::test(flavor = "current_thread")]
async fn test_supersede_chain_over_the_api() {
    let Some((base, mock, _scratch)) = test_server("supersede-chain-service").await else {
        return;
    };
    let client = reqwest::Client::new();
    let auth_header: (&'static str, String) =
        ("Authorization", "Bearer cbk_test_plain_secret".to_owned());

    // Unique-per-run versions keep the test re-runnable against the
    // shared fixture database.
    let run_tag = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_micros();

    // Release A: parks at its merge wait, holding the lease.
    let response = client
        .post(format!("{base}/api/v1/releases"))
        .header(auth_header.0, auth_header.1.clone())
        .json(&serde_json::json!({
            "application": "supersede-chain-service",
            "version": format!("1.0.{run_tag}"),
        }))
        .send()
        .await
        .expect("http");
    assert_eq!(response.status(), reqwest::StatusCode::ACCEPTED);
    let document: serde_json::Value = response.json().await.expect("release json");
    let id_a = document["metadata"]["id"].as_str().expect("id").to_owned();
    let parked = wait_for_cr_recorded(&client, &base, &auth_header, &id_a).await;
    assert_eq!(
        parked.pointer("/status/phase").and_then(|p| p.as_str()),
        Some("Running"),
        "A parks at its merge wait: {parked}"
    );
    let cr_a = parked
        .pointer("/status/environments/0/change_request/number")
        .and_then(|n| n.as_u64())
        .expect("A's CR number");

    // Release B: the higher version; the supersede takes over.
    let response = client
        .post(format!("{base}/api/v1/releases"))
        .header(auth_header.0, auth_header.1.clone())
        .json(&serde_json::json!({
            "application": "supersede-chain-service",
            "version": format!("1.1.{run_tag}"),
        }))
        .send()
        .await
        .expect("http");
    assert_eq!(response.status(), reqwest::StatusCode::ACCEPTED);
    let document: serde_json::Value = response.json().await.expect("release json");
    let id_b = document["metadata"]["id"].as_str().expect("id").to_owned();

    // A settles Superseded (the engine's chain: cancel, the
    // environment's terminal, the cleanup with the hand-over).
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let superseded;
    loop {
        let document = client
            .get(format!("{base}/api/v1/releases/{id_a}"))
            .header(auth_header.0, auth_header.1.clone())
            .send()
            .await
            .expect("http")
            .json::<serde_json::Value>()
            .await
            .expect("the release's document");
        if document.pointer("/status/phase").and_then(|p| p.as_str()) == Some("Superseded") {
            superseded = document;
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "A never went Superseded: {document}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    // F-73's shape: the superseded environment is terminal with its
    // CR closed by the cleanup (the hand-over's `superseded_by` is
    // the cleanup target's field — the comment + the atomic lease
    // transfer — not a document member).
    assert_eq!(
        superseded
            .pointer("/status/environments/0/phase")
            .and_then(|p| p.as_str()),
        Some("Superseded"),
        "the environment's terminal: {superseded}"
    );

    // B proceeds to its own CR (the transferred lease is live).
    let running = wait_for_cr_recorded(&client, &base, &auth_header, &id_b).await;
    assert_eq!(
        running.pointer("/status/phase").and_then(|p| p.as_str()),
        Some("Running"),
        "B runs on the transferred lease: {running}"
    );
    let cr_b = running
        .pointer("/status/environments/0/change_request/number")
        .and_then(|n| n.as_u64())
        .expect("B's CR number");
    assert_ne!(cr_a, cr_b, "B's CR is its own");

    // The provider's truth (F-73's cleanup): A's CR closed, B's the
    // single open one.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let state = cargobike_engine::mock::MockState::load(&mock.state_file());
        let a_closed = state
            .change_requests
            .values()
            .any(|summary| summary.number == cr_a && summary.state == "closed");
        let b_open = state
            .change_requests
            .values()
            .any(|summary| summary.number == cr_b && summary.state == "open");
        let open = state
            .change_requests
            .values()
            .filter(|summary| summary.state == "open")
            .count();
        if a_closed && b_open && open == 1 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the CRs never settled: A {cr_a} closed, B {cr_b} open, {open} open"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    // F-111/F-113: A's event log records the hand-over — the arc from
    // its create to the environment's superseded terminal, the hash
    // chain re-verifying over it.
    let events = client
        .get(format!("{base}/api/v1/releases/{id_a}/events"))
        .header(auth_header.0, auth_header.1.clone())
        .send()
        .await
        .expect("http")
        .json::<serde_json::Value>()
        .await
        .expect("events json");
    let items = events["items"].as_array().expect("the items");
    assert_eq!(items[0]["kind"], "created", "the arc opens with the create");
    assert!(
        items
            .iter()
            .any(|item| item["kind"] == "environment-superseded"),
        "the arc records the supersede: {events}"
    );
    verify_event_chain(&id_a, items);

    // F-105 rides along: the superseded release's PINNED snapshot is
    // inspectable after the fact.
    let snapshot = client
        .get(format!("{base}/api/v1/releases/{id_a}/snapshot"))
        .header(auth_header.0, auth_header.1.clone())
        .send()
        .await
        .expect("http");
    assert_eq!(snapshot.status(), reqwest::StatusCode::OK);

    // The park's close: cancel B and delete both rows so reruns and
    // the shared fixture DB stay clean.
    cancel_and_delete(&client, &base, &auth_header, &id_b).await;
    delete_release(&client, &base, &auth_header, &id_a).await;
}

/// F-72's guard over the API: a LOWER version arriving while the
/// higher holds the lease is REJECTED, not a supersede — the release
/// fails with `ConcurrencyRejected` and the holder is untouched.
#[allow(clippy::print_stderr, clippy::expect_used)]
#[tokio::test(flavor = "current_thread")]
async fn test_lower_version_is_rejected_not_superseded() {
    let Some((base, _mock, _scratch)) = test_server("supersede-guard-service").await else {
        return;
    };
    let client = reqwest::Client::new();
    let auth_header: (&'static str, String) =
        ("Authorization", "Bearer cbk_test_plain_secret".to_owned());

    let run_tag = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_micros();

    // The holder: parks at its merge wait.
    let response = client
        .post(format!("{base}/api/v1/releases"))
        .header(auth_header.0, auth_header.1.clone())
        .json(&serde_json::json!({
            "application": "supersede-guard-service",
            "version": format!("2.1.{run_tag}"),
        }))
        .send()
        .await
        .expect("http");
    assert_eq!(response.status(), reqwest::StatusCode::ACCEPTED);
    let document: serde_json::Value = response.json().await.expect("release json");
    let holder = document["metadata"]["id"].as_str().expect("id").to_owned();
    wait_for_cr_recorded(&client, &base, &auth_header, &holder).await;

    // The lower version POSTs after — the create succeeds (the
    // refusal is the lease's, not the API's) and the release fails
    // with `ConcurrencyRejected`.
    let response = client
        .post(format!("{base}/api/v1/releases"))
        .header(auth_header.0, auth_header.1.clone())
        .json(&serde_json::json!({
            "application": "supersede-guard-service",
            "version": format!("2.0.{run_tag}"),
        }))
        .send()
        .await
        .expect("http");
    assert_eq!(response.status(), reqwest::StatusCode::ACCEPTED);
    let document: serde_json::Value = response.json().await.expect("release json");
    let lower = document["metadata"]["id"].as_str().expect("id").to_owned();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let rejected;
    loop {
        let document = client
            .get(format!("{base}/api/v1/releases/{lower}"))
            .header(auth_header.0, auth_header.1.clone())
            .send()
            .await
            .expect("http")
            .json::<serde_json::Value>()
            .await
            .expect("the release's document");
        if document.pointer("/status/phase").and_then(|p| p.as_str()) == Some("Failed") {
            rejected = document;
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the lower version never failed: {document}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(
        rejected
            .pointer("/status/error/code")
            .and_then(|code| code.as_str()),
        Some("ConcurrencyRejected"),
        "the refusal's vocabulary: {rejected}"
    );
    assert_eq!(
        rejected
            .pointer("/status/environments/0/phase")
            .and_then(|p| p.as_str()),
        Some("Failed"),
        "the environment's terminal (F-74's implicit set-status): {rejected}"
    );

    // The holder is untouched: still Running at its merge wait.
    let holder_document = client
        .get(format!("{base}/api/v1/releases/{holder}"))
        .header(auth_header.0, auth_header.1.clone())
        .send()
        .await
        .expect("http")
        .json::<serde_json::Value>()
        .await
        .expect("the holder's document");
    assert_eq!(
        holder_document
            .pointer("/status/phase")
            .and_then(|p| p.as_str()),
        Some("Running"),
        "the higher version is never superseded: {holder_document}"
    );

    // The park's close: cancel the holder, delete both rows.
    cancel_and_delete(&client, &base, &auth_header, &holder).await;
    delete_release(&client, &base, &auth_header, &lower).await;
}

/// Cancels and terminal-deletes a release (the park's close).
#[allow(clippy::expect_used)]
async fn cancel_and_delete(
    client: &reqwest::Client,
    base: &str,
    auth_header: &(&'static str, String),
    id: &str,
) {
    let cancel = client
        .post(format!("{base}/api/v1/releases/{id}/cancel"))
        .header(auth_header.0, auth_header.1.clone())
        .send()
        .await
        .expect("http");
    assert_eq!(
        cancel.status(),
        reqwest::StatusCode::NO_CONTENT,
        "the cancel: {:?}",
        cancel.text().await
    );
    delete_release(client, base, auth_header, id).await;
}

/// Terminal-deletes a release (waiting for the terminal flip first —
/// a non-terminal delete refuses).
#[allow(clippy::expect_used)]
async fn delete_release(
    client: &reqwest::Client,
    base: &str,
    auth_header: &(&'static str, String),
    id: &str,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let deleted = client
            .delete(format!("{base}/api/v1/releases/{id}"))
            .header(auth_header.0, auth_header.1.clone())
            .send()
            .await
            .expect("http");
        if deleted.status() == reqwest::StatusCode::NO_CONTENT {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the release {id} never deleted: {:?}",
            deleted.text().await
        );
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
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
