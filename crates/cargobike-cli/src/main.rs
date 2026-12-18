//! The Cargobike CLI binary: the context machine
//! plus the release lifecycle (theirs commands). No database
//! dependencies; the server's API is the only peer.

use std::path::{Path, PathBuf};

use cargobike_cli::ci;
use cargobike_cli::client::{CallError, Client};
use cargobike_cli::config::{self, OutputFormat};
use cargobike_cli::render;
use cargobike_cli::validate;
use cargobike_cli::watch;
use clap::{Parser, Subcommand};
use uuid::Uuid;

#[derive(Parser, Clone)]
#[command(name = "cargobike", about = "Talk to a Cargobike release server")]
struct Cli {
    /// The config file ( `CARGOBIKE_CONFIG`,
    /// `~/.config/cargobike/config.yaml`).
    #[arg(long, global = true, env = "CARGOBIKE_CONFIG")]
    config: Option<String>,

    /// The server base URL (the flag overrides the context).
    #[arg(long, global = true, env = "CARGOBIKE_URL")]
    url: Option<String>,

    /// Bless plain `http://` for development hosts .
    #[arg(long, global = true)]
    allow_http: bool,

    /// The context to use instead of the file's current one
    /// (`CARGOBIKE_CONTEXT` env).
    #[arg(long, global = true, env = "CARGOBIKE_CONTEXT")]
    context: Option<String>,

    /// The output format (the flag overrides the defaults;
    /// `CARGOBIKE_OUTPUT` fills in when the flag is missing).
    #[arg(short = 'o', long, global = true, env = "CARGOBIKE_OUTPUT")]
    output: Option<OutputFormat>,

    /// The auth's type override (`none`, `api-key`, `exec`,
    /// `github-actions`; `CARGOBIKE_AUTH` fills in).
    #[arg(long, global = true, env = "CARGOBIKE_AUTH")]
    auth: Option<String>,

    /// The Actions token's audience override (`CARGOBIKE_AUDIENCE`
    /// fills in; the built-in default is `cargobike`).
    #[arg(long, global = true, env = "CARGOBIKE_AUDIENCE")]
    audience: Option<String>,

    /// A custom CA bundle for the server (GHES and private CAs;
    /// `CARGOBIKE_CA_FILE` fills in; the `~`-prefixed paths join HOME).
    #[arg(long, global = true, env = "CARGOBIKE_CA_FILE")]
    ca_file: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Subcommand)]
enum Command {
    /// Named server contexts .
    Context {
        #[command(subcommand)]
        command: ContextCommand,
    },
    /// The release lifecycle (, ..).
    Release {
        #[command(subcommand)]
        command: ReleaseCommand,
    },
    /// The application registry (F-106/F-10: the names and their
    /// availability).
    Application {
        #[command(subcommand)]
        command: ApplicationCommand,
    },
    /// Validates config and template YAML offline (US-13/F-30): the
    /// shared registry rules plus the template compiler, over the
    /// local files — no server, no provider.
    Validate {
        /// The server config file (defaults: `CARGOBIKE_SERVER_CONFIG`,
        /// then `./cargobike.yaml`, then `/etc/cargobike/config.yaml`).
        /// A String like the global `--config` (clap's global
        /// propagation refuses mixed types on one flag name).
        #[arg(long)]
        config: Option<String>,
        /// F-10's strict half: verify every declared `source.path`
        /// against its provider's own truth — needs provider
        /// credentials and the network; fail-on-error.
        #[arg(long)]
        resolve: bool,
    },
}

#[derive(Clone, Subcommand)]
enum ContextCommand {
    /// Lists the config's contexts (the current one marked).
    List,
    /// Switches the current context (the rewrites the config file).
    Use {
        /// The context name to activate.
        name: String,
    },
}

#[derive(Clone, Subcommand)]
enum ReleaseCommand {
    /// Creates a release (; the server answers 202 or the duplicate's
    /// 200 with the existing release).
    Create {
        /// The application name (the its allowlist decides who may release).
        application: String,
        /// The release version (the its template's versioning scheme).
        version: String,
        /// Wait until the release reaches a terminal phase (the coarse
        /// polling; the SSE watch replaces this later).
        #[arg(long)]
        wait: bool,
        /// The wait's cap (the humantime, e.g. `30m`); exit 3 on expiry.
        #[arg(long)]
        timeout: Option<String>,
    },
    /// Lists releases (the cursor paging; newest first).
    List {
        /// Filter by the application name.
        #[arg(short = 'a', long)]
        application: Option<String>,
        /// Filter by the phase.
        #[arg(long)]
        phase: Option<String>,
        /// Filter by the version string.
        #[arg(long)]
        version: Option<String>,
        /// Filter to releases updated at-or-after this instant: an RFC
        /// 3339 stamp (2026-10-02T00:00:00Z) or a humantime duration
        /// (24h, 90m) relative to now.
        #[arg(long)]
        since: Option<String>,
        /// The page size (1-500).
        #[arg(long, default_value = "50")]
        limit: u32,
    },
    /// Watches the release over SSE (US-4): the event log streams
    /// live; exit codes 0/1/2/3 gate CI (10/11/12 the client
    /// failures).
    Watch {
        /// The release ID (UUIDv7).
        id: Uuid,
        /// Return once this environment reaches a terminal phase (a
        /// Skipped counts as success).
        #[arg(long)]
        until: Option<String>,
        /// The watch's cap (the humantime, e.g. `30m`); exit 3 on
        /// expiry.
        #[arg(long)]
        timeout: Option<String>,
    },
    /// Prints the release document (with the event log when asked).
    Get {
        /// The release ID (UUIDv7).
        id: Uuid,
        /// Appends the release's event log (US-3): the table adds the
        /// `sequence, at, kind, environment, reason` rows; JSON/YAML
        /// wrap as `{release, events}`.
        #[arg(long)]
        events: bool,
    },
    /// Cancels a pending release (; the server's cleanup starts).
    Cancel {
        /// The release ID (UUIDv7).
        id: Uuid,
    },
    /// Submits an approval decision (F-59): the environment's parked
    /// `wait: approval` step. Without `--step`, the release's current
    /// pending step is read and used (the natural UX; a missing pending
    /// step is the 409 to show).
    Approve {
        /// The release ID (UUIDv7).
        id: Uuid,
        /// The environment whose approval step is parked.
        #[arg(long)]
        environment: String,
        /// The parked step's ID (default: the release's current
        /// pending step).
        #[arg(long)]
        step: Option<String>,
        /// The decision (default `approve`).
        #[arg(long, default_value = "approve")]
        decision: String,
        /// An optional comment.
        #[arg(long)]
        comment: Option<String>,
    },
    /// Retries a failed release: the fork re-runs from the last
    /// failure (same release ID, a new attempt appended); `--new`
    /// copies it into a fresh row with `retried_from` instead.
    Retry {
        /// The release ID (UUIDv7).
        id: Uuid,
        /// Create a NEW release carrying `retried_from` instead of
        /// forking the failed attempt in place.
        #[arg(long)]
        new: bool,
    },
    /// Deletes a terminal release's row (the event log is retained
    ///); terminal-only releases.
    Delete {
        /// The release ID (UUIDv7).
        id: Uuid,
    },
}

fn main() {
    std::process::exit(real_main());
}

/// The CLI's error paths: 1 config, 2 the verb's vocabulary below.
#[allow(clippy::print_stderr)] // the CLI contract: errors on stderr
fn real_main() -> i32 {
    let cli = Cli::parse();
    // The offline validate needs no server context — it runs before
    // the CLI's own context config load (a fresh machine validates).
    if let Command::Validate { config, resolve } = &cli.command {
        let path = config
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| validate::default_config_path(None));
        if *resolve {
            return run_validate_resolve(&path);
        }
        return run_validate(&path);
    }
    let path = config::config_path(cli.config.clone(), home_dir());
    let config = match config::load(&path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("{error}");
            return 1;
        }
    };
    match cli.command.clone() {
        Command::Context { command } => match command {
            ContextCommand::List => {
                list_contexts(&config);
                0
            }
            ContextCommand::Use { name } => use_context(&path, &config, name.as_str()),
        },
        Command::Release { command } => match run_release(command, &cli) {
            Ok(exit_code) => exit_code,
            Err((code, message)) => {
                eprintln!("{message}");
                code
            }
        },
        Command::Application { command } => match run_application(command, &cli) {
            Ok(exit_code) => exit_code,
            Err((code, message)) => {
                eprintln!("{message}");
                code
            }
        },
        Command::Validate { .. } => run_validate(&PathBuf::from("/etc/cargobike/config.yaml")),
    }
}

/// The validate verb: every failure renders as a miette diagnostic
/// (the source span when the failure is a parse error); exit 1.
#[allow(clippy::print_stdout, clippy::print_stderr)]
fn run_validate(config_path: &Path) -> i32 {
    match validate::run(config_path) {
        Ok(validated) => print_validated(&validated),
        Err(failures) => print_failures(failures),
    }
}

/// `--resolve` (F-10's strict half): the offline pass plus the
/// provider-verifying checks — the one validate mode that needs a
/// runtime (the provider calls are async).
#[allow(clippy::print_stdout, clippy::print_stderr)]
fn run_validate_resolve(config_path: &Path) -> i32 {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("validate: the runtime refused: {error}");
            return 1;
        }
    };
    runtime.block_on(async {
        match validate::run_resolve(config_path).await {
            Ok(validated) => print_validated(&validated),
            Err(failures) => print_failures(failures),
        }
    })
}

/// The counted success line.
#[allow(clippy::print_stdout)]
fn print_validated(validated: &validate::Validated) -> i32 {
    println!(
        "validate: ok ({} application{}, {} template{})",
        validated.applications,
        if validated.applications == 1 { "" } else { "s" },
        validated.templates,
        if validated.templates == 1 { "" } else { "s" },
    );
    0
}

/// Every failure as a miette diagnostic (the source span when the
/// failure is a parse error); exit 1.
#[allow(clippy::print_stderr)]
fn print_failures(failures: Vec<validate::ValidationFailure>) -> i32 {
    let count = failures.len();
    for failure in failures {
        let report = diagnostic(&failure);
        eprintln!("{report:?}");
    }
    eprintln!("validate: {count} failure(s)");
    1
}

/// One failure to a miette report: the parse failures carry the
/// file's span; the rule failures name their file plainly.
fn diagnostic(failure: &validate::ValidationFailure) -> miette::Report {
    let source = miette::NamedSource::new(
        failure.source.display().to_string(),
        std::fs::read_to_string(&failure.source).unwrap_or_default(),
    );
    match failure.span {
        Some((line, column)) => miette::miette!(
            labels = [miette::LabeledSpan::underline(line_span_offset(
                &source, line, column,
            ))],
            "{}",
            failure.message
        )
        .with_source_code(source),
        None => miette::miette!("{}", failure.message).with_source_code(source),
    }
}

/// The byte offset of a (line, column) pair inside the source —
/// miette labels are byte offsets, the YAML markers are line/column.
fn line_span_offset(source: &miette::NamedSource<String>, line: usize, column: usize) -> usize {
    let text = source.inner();
    let mut offset = 0usize;
    for (index, current) in text.lines().enumerate() {
        if index + 1 == line {
            return offset + (column.saturating_sub(1)).min(current.len());
        }
        offset += current.len() + 1;
    }
    offset
}

/// The release verb: resolve the target, then run it under tokio (the
/// client's construction waits: the Actions' token's exchange is a
/// request).
fn run_release(command: ReleaseCommand, cli: &Cli) -> Result<i32, (i32, String)> {
    let config = load_config(cli)?;
    let overrides = config::Overrides {
        url: cli.url.clone(),
        allow_http: cli.allow_http,
        context: cli.context.clone(),
        auth: cli.auth.clone(),
        audience: cli.audience.clone(),
        ca_file: cli.ca_file.clone(),
        output: cli.output,
    };
    let resolved = config::resolve(&config, &overrides).map_err(|failure| (1, failure.0))?;
    let output = resolved.output;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|failure| (12, format!("the runtime refused: {failure}")))?;
    runtime.block_on(async {
        let client = Client::new(&resolved).await.map_err(call_failure)?;
        release_verb(command, &client, output).await
    })
}

/// The application verbs' entry (the release's twin: resolve the
/// context, build the client, run the verb).
fn run_application(command: ApplicationCommand, cli: &Cli) -> Result<i32, (i32, String)> {
    let config = load_config(cli)?;
    let overrides = config::Overrides {
        url: cli.url.clone(),
        allow_http: cli.allow_http,
        context: cli.context.clone(),
        auth: cli.auth.clone(),
        audience: cli.audience.clone(),
        ca_file: cli.ca_file.clone(),
        output: cli.output,
    };
    let resolved = config::resolve(&config, &overrides).map_err(|failure| (1, failure.0))?;
    let output = resolved.output;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|failure| (12, format!("the runtime refused: {failure}")))?;
    runtime.block_on(async {
        let client = Client::new(&resolved).await.map_err(call_failure)?;
        application_verb(command, &client, output).await
    })
}

/// The application registry's verbs: `list` walks the server's F-106
/// surface — names, templates, and the F-10 availability (an
/// unavailable app prints its reason).
#[allow(clippy::print_stdout, clippy::print_stderr)]
async fn application_verb(
    command: ApplicationCommand,
    client: &Client,
    output: OutputFormat,
) -> Result<i32, (i32, String)> {
    match command {
        ApplicationCommand::List => {
            let body = client
                .get_json("/api/v1/applications")
                .await
                .map_err(call_failure)?;
            match output {
                OutputFormat::Table => {
                    for app in body["applications"].as_array().unwrap_or(&Vec::new()) {
                        let name = app["name"].as_str().unwrap_or_default();
                        let template = app["template"].as_str().unwrap_or_default();
                        let available = match app["available"].as_bool() {
                            Some(true) => "available".to_owned(),
                            Some(false) => {
                                let reason = app["unavailable_reason"].as_str().unwrap_or_default();
                                if reason.is_empty() {
                                    "unavailable".to_owned()
                                } else {
                                    format!("unavailable: {reason}")
                                }
                            }
                            None => "unknown".to_owned(),
                        };
                        println!("{name}\t{template}\t{available}");
                    }
                }
                OutputFormat::Json | OutputFormat::Yaml => {
                    let rendered = render::documents(output, &body)
                        .map_err(|failure| (12, failure.to_string()))?;
                    print!("{rendered}");
                }
            }
            Ok(0)
        }
    }
}

#[allow(clippy::print_stderr)]
fn load_config(cli: &Cli) -> Result<config::ConfigFile, (i32, String)> {
    let path = config::config_path(cli.config.clone(), home_dir());
    config::load(&path).map_err(|failure| (1, failure.0))
}

/// The (the exit, message) pair a client failure becomes.
fn call_failure(failure: CallError) -> (i32, String) {
    (exit_code(&failure), failure.to_string())
}

use cargobike_cli::client::exit_code;

/// HOME is the config path's root; the CLI prints and exits when it
/// is missing (the server config in `CARGOBIKE_CONFIG`-hide setups
/// doesn't run this).
#[allow(clippy::print_stderr)]
fn home_dir() -> PathBuf {
    std::env::var("HOME")
        .ok()
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            eprintln!("the CLI needs HOME for the config file's default path");
            std::process::exit(1);
        })
}

/// The query value's minimal percent-encoding (the reserved set; a
/// three-liner keeps `urlencoding` out of the appendix).
fn encode_query_value(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char)
            }
            other => encoded.push_str(&format!("%{other:02X}")),
        }
    }
    encoded
}

/// The `--since` arg: an RFC 3339 instant passes through; a duration
/// (humantime, e.g. `24h`, `30m`) subtracts from the current instant.
/// Anything else passes through (the server's RFC 3339 parse refusal
/// surfaces the problem document).
fn encode_since_arg(text: &str) -> String {
    if time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339).is_ok() {
        return encode_query_value(text);
    }
    match humantime::parse_duration(text) {
        Ok(span) => {
            let now = time::OffsetDateTime::now_utc();
            let past =
                now.checked_sub(time::Duration::try_from(span).unwrap_or(time::Duration::ZERO));
            let stamp = past
                .unwrap_or(now)
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default();
            encode_query_value(&stamp)
        }
        Err(_) => encode_query_value(text),
    }
}

/// The application registry's verbs (F-106: `application list`).
#[derive(Clone, Subcommand)]
enum ApplicationCommand {
    /// Lists the registered applications (F-10: an unverified
    /// verified-path label shows as unavailable with its reason).
    List,
}

/// The verbs (theirs shapes: flat bodies; the problem details surfaced);
/// `output` is the resolved format every render obeys.
#[allow(clippy::print_stdout, clippy::print_stderr)]
async fn release_verb(
    command: ReleaseCommand,
    client: &Client,
    output: OutputFormat,
) -> Result<i32, (i32, String)> {
    let url = "/api/v1/releases".to_owned();
    match command {
        ReleaseCommand::Create {
            application,
            version,
            wait,
            timeout,
        } => {
            // F-84's untrusted half: the Actions environment's CI
            // facts ride the body as annotations (the server's
            // verified claims stay the authority; `metadata.annotations`
            // is the only thing these can become). The body's ONE shape
            // is the api crate's DTO (§16 rule 12) — serialised, not
            // hand-built.
            let request = cargobike_api::CreateReleaseRequest {
                application: application.to_owned(),
                version: version.to_owned(),
                annotations: ci::CiContext::from_environment().map(|context| context.annotations()),
                sha: None,
            };
            let body = serde_json::to_value(&request).map_err(|failure| {
                (
                    12,
                    format!("the create body refused to serialise: {failure}"),
                )
            })?;
            let document = client.post_json(&url, body).await.map_err(call_failure)?;
            let rendered = render::documents(output, &document)
                .map_err(|failure| (12, failure.to_string()))?;
            print!("{rendered}");
            let Some(id) = document
                .pointer("/metadata/id")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
            else {
                return Err((12, "the create answered without an id".to_owned()));
            };
            if !wait {
                return Ok(0);
            }
            // US-4's other door: `create --wait` is the watch without
            // an `--until` (the polling stopgap is gone).
            let outcome = watch::watch(client, id.as_str(), None, timeout.as_deref())
                .await
                .map_err(watch_failure)?;
            finish_watch(outcome).await
        }
        ReleaseCommand::Watch { id, until, timeout } => {
            let outcome = watch::watch(
                client,
                &id.to_string(),
                until.as_deref(),
                timeout.as_deref(),
            )
            .await
            .map_err(watch_failure)?;
            finish_watch(outcome).await
        }
        ReleaseCommand::List {
            application,
            phase,
            version,
            since,
            limit,
        } => {
            let mut query = vec![format!("limit={limit}")];
            if let Some(application) = application {
                query.push(format!("application={}", encode_query_value(&application)));
            }
            if let Some(phase) = phase {
                query.push(format!("phase={}", encode_query_value(&phase)));
            }
            if let Some(version) = version {
                query.push(format!("version={}", encode_query_value(&version)));
            }
            if let Some(since) = since {
                query.push(format!("since={}", encode_since_arg(&since)));
            }
            // The cursor walk (deep listings stop at page 1): while
            // the page says more exists, the next request carries the
            // cursor as `after` and the items accumulate.
            let mut items: Vec<serde_json::Value> = Vec::new();
            let mut after: Option<String> = None;
            loop {
                let mut query = query.clone();
                if let Some(cursor) = &after {
                    query.push(format!("after={cursor}"));
                }
                let path = format!("{}?{}", url, query.join("&"));
                let page = client.get_json(&path).await.map_err(call_failure)?;
                if let Some(rows) = page["items"].as_array() {
                    items.extend(rows.iter().cloned());
                }
                let has_more = page["has_more"].as_bool().unwrap_or(false);
                after = page["cursor"]
                    .as_str()
                    .filter(|_| has_more)
                    .map(str::to_owned);
                if after.is_none() {
                    break;
                }
            }
            let page = serde_json::json!({
                "items": items,
                "cursor": null,
                "has_more": false,
            });
            let rendered =
                render::documents(output, &page).map_err(|failure| (12, failure.to_string()))?;
            print!("{rendered}");
            Ok(0)
        }
        ReleaseCommand::Get { id, events } => {
            let document = client
                .get_json(&format!("{url}/{id}"))
                .await
                .map_err(call_failure)?;
            if !events {
                let rendered = render::documents(output, &document)
                    .map_err(|failure| (12, failure.to_string()))?;
                print!("{rendered}");
                return Ok(0);
            }
            // US-3's `--events`: the event log beside the document.
            // The table keeps the document's row and adds the log's;
            // the structured formats wrap as `{release, events}` (one
            // parseable document, not two blobs).
            let body = client
                .get_json(&format!("{url}/{id}/events?limit=500"))
                .await
                .map_err(call_failure)?;
            let items = body
                .get("items")
                .and_then(serde_json::Value::as_array)
                .cloned()
                .unwrap_or_default();
            match output {
                OutputFormat::Table => {
                    let rendered = render::documents(output, &document)
                        .map_err(|failure| (12, failure.to_string()))?;
                    print!("{rendered}");
                    for row in render::event_rows(&items) {
                        println!("{}", row.join("\t"));
                    }
                }
                _ => {
                    let wrapped = serde_json::json!({
                        "release": document,
                        "events": items,
                    });
                    let rendered = render::documents(output, &wrapped)
                        .map_err(|failure| (12, failure.to_string()))?;
                    print!("{rendered}");
                }
            }
            Ok(0)
        }
        ReleaseCommand::Retry { id, new } => {
            let document = client
                .post_json(
                    &format!("{url}/{id}/retry"),
                    serde_json::json!({ "new": new }),
                )
                .await
                .map_err(call_failure)?;
            let rendered = render::documents(output, &document)
                .map_err(|failure| (12, failure.to_string()))?;
            print!("{rendered}");
            Ok(0)
        }
        ReleaseCommand::Cancel { id } => {
            client
                .post_json(&format!("{url}/{id}/cancel"), serde_json::json!({}))
                .await
                .map_err(call_failure)?;
            println!("cancel accepted; the drain will run inline");
            Ok(0)
        }
        ReleaseCommand::Approve {
            id,
            environment,
            step,
            decision,
            comment,
        } => {
            // The step defaults to the release's CURRENT pending step
            // (F-20b's binding read back); a release without one is
            // the server's 409 to surface verbatim.
            let step_id = match step {
                Some(step) => step,
                None => {
                    let document = client
                        .get_json(&format!("{url}/{id}"))
                        .await
                        .map_err(call_failure)?;
                    document
                        .pointer("/status/environments")
                        .and_then(serde_json::Value::as_array)
                        .and_then(|environments| {
                            environments.iter().find(|record| {
                                record.get("name").and_then(serde_json::Value::as_str)
                                    == Some(environment.as_str())
                            })
                        })
                        .and_then(|record| {
                            record
                                .get("pending_step")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned)
                        })
                        .ok_or((
                            1,
                            format!(
                                "the environment `{environment}` of the release {id} \
is not awaiting an approval"
                            ),
                        ))?
                }
            };
            let outcome = client
                .post_json(
                    &format!("{url}/{id}/approvals"),
                    serde_json::json!({
                        "environment": environment,
                        "step_id": step_id,
                        "decision": decision,
                        "comment": comment,
                    }),
                )
                .await
                .map_err(call_failure)?;
            // The endpoint's threshold shape: `{accepted, decision,
            // approvals, required}` — one approval below the threshold
            // records but does not fire; the fire is the workflow's
            // wake.
            let accepted = outcome
                .get("accepted")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let approvals = outcome
                .get("approvals")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or_default();
            let required = outcome
                .get("required")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or_default();
            if accepted {
                println!("{decision} accepted; the release will advance");
            } else {
                println!("{decision} recorded ({approvals}/{required} approvals)");
            }
            Ok(0)
        }
        ReleaseCommand::Delete { id } => {
            client
                .delete(&format!("{url}/{id}"))
                .await
                .map_err(call_failure)?;
            println!("deleted");
            Ok(0)
        }
    }
}

/// The wait: polls every second until a terminal phase.
/// The watch's ending: the outcome's message prints (the Skipped
/// environment's success note especially), the code is the exit.
#[allow(clippy::print_stdout)] // the CLI's own output contract
async fn finish_watch(outcome: watch::WatchOutcome) -> Result<i32, (i32, String)> {
    if !outcome.message.is_empty() {
        println!("{}", outcome.message);
    }
    Ok(outcome.code)
}

/// The watch's (code, message) failure shape.
fn watch_failure(failure: (i32, String)) -> (i32, String) {
    failure
}

// ---- context commands -------------------------------------------------------

/// `context list`: the current context marked `*`.
#[allow(clippy::print_stdout, clippy::print_stderr)]
fn list_contexts(config: &config::ConfigFile) {
    if config.contexts.is_empty() {
        println!("no contexts in the config file; set CARGOBIKE_URL, or add contexts:");
        return;
    }
    for context in &config.contexts {
        let marker = config
            .current_context
            .as_deref()
            .is_some_and(|name| name == context.name);
        let marker = if marker { '*' } else { ' ' };
        println!("{marker} {} {}", context.name, context.url);
    }
}

/// `context use <name>`: rewrites the file; exit 2 on an unknown name.
#[allow(clippy::print_stderr, clippy::print_stdout)]
fn use_context(path: &PathBuf, config: &config::ConfigFile, name: &str) -> i32 {
    if !config.contexts.iter().any(|context| context.name == name) {
        eprintln!("no context named `{name}`; see `cargobike context list`");
        return 2;
    }
    let mut updated = config.clone();
    updated.current_context = Some(name.to_owned());
    if let Err(refusal) = config::save(path, &updated) {
        eprintln!("{refusal}");
        return 3;
    }
    println!("now using the `{name}` context");
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_encode_query_value_percent_encodes_the_reserved_set() {
        assert_eq!(encode_query_value("my-service"), "my-service");
        assert_eq!(
            encode_query_value("2026-10-02T00:00:00Z"),
            "2026-10-02T00%3A00%3A00Z"
        );
        assert_eq!(encode_query_value("a b&c=d"), "a%20b%26c%3Dd");
    }

    #[test]
    fn test_since_args_parse_before_the_request() {
        // RFC 3339 passes through verbatim.
        assert_eq!(
            encode_since_arg("2026-10-02T00:00:00Z"),
            "2026-10-02T00%3A00%3A00Z"
        );
        // A humantime duration becomes a parseable RFC 3339 instant.
        let encoded = encode_since_arg("24h");
        let decoded = encoded
            .replace("%3A", ":")
            .replace("%2B", "+")
            .replace("%2D", "-");
        time::OffsetDateTime::parse(&decoded, &time::format_description::well_known::Rfc3339)
            .expect("a duration since yields an RFC 3339 stamp");
        // Garbage passes through (the server's refusal is the surface).
        assert_eq!(encode_since_arg("not-a-time"), "not-a-time");
    }

    #[tokio::test(flavor = "current_thread")]
    #[allow(clippy::print_stderr)]
    async fn test_the_list_sends_the_since_query() {
        use cargobike_cli::client::Client;
        use cargobike_cli::config::{AuthConfig, Resolved};
        use wiremock::matchers::{method, path, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/releases"))
            .and(query_param("since", "2026-10-02T00:00:00Z"))
            .respond_with(|_: &wiremock::Request| {
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "items": [],
                    "cursor": null
                }))
            })
            .expect(1)
            .mount(&server)
            .await;

        let resolved = Resolved {
            url: server.uri(),
            auth: AuthConfig::None,
            ca_file: None,
            output: cargobike_cli::config::OutputFormat::Json,
        };
        let client = Client::new(&resolved).await.expect("the client builds");
        let page = client
            .get_json(&format!(
                "/api/v1/releases?limit=50&since={}",
                encode_since_arg("2026-10-02T00:00:00Z")
            ))
            .await
            .expect("the list");
        assert_eq!(page["items"], serde_json::json!([]));
    }
}
