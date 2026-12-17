mod self_update;
mod updater;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use assay_core::{
    AssayConfig, AssayError, AssayPaths, AssertionSpec, Candidate, CandidatePatch, Experiment,
    Result, ReviewComment, ReviewIntent, RunRecord, Scenario, TranslationStatus, new_id, now_iso,
    parse_cli_value, resolve_candidate_base_request,
};
use assay_replay::{
    ReplayOptions, build_continuation_request, execute_replay, fetch_source_request,
    resolve_observer_url, resolve_target,
};
use assay_server::http::{AppState, serve};
use assay_server::mcp::McpServer;
use assay_store::AssayStore;
use assay_translate::{
    queue_experiment_hunks, spawn_background_translate_worker, translate_experiment_now,
};
use clap::{Args, Parser, Subcommand};
use serde_json::{Value, json};

#[derive(Debug, Parser)]
#[command(
    name = "assay",
    version = concat!(env!("CARGO_PKG_VERSION"), " (", env!("ASSAY_GIT_SHA"), ")"),
    about = "Local LLM request replay, translated prompt diff review, and native MCP App workbench"
)]
struct Cli {
    /// Override config file path (default ~/.config/assay/config.toml)
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// Override data directory (default ~/.local/share/assay)
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Quick single-shot replay from a local JSON file or configured external source
    Replay(Box<ReplayCmd>),
    /// Import a request/log JSON as a new experiment baseline
    Import(ImportCmd),
    /// List experiments (optionally filtered by conversation ID)
    List(ListCmd),
    /// Show detailed JSON for an experiment
    Show(ShowCmd),
    /// Manage prompt candidates
    Candidate {
        #[command(subcommand)]
        cmd: CandidateSub,
    },
    /// Manage evaluation scenarios and assertions
    Scenario {
        #[command(subcommand)]
        cmd: ScenarioSub,
    },
    /// Run a candidate in an experiment against a target
    Run(Box<RunCmd>),
    /// Continue a recorded tool call with supplied tool results
    Continue(Box<ContinueCmd>),
    /// Show prompt diff (and cached Chinese translations) in terminal
    Diff(DiffCmd),
    /// Manage inline review comments
    Review {
        #[command(subcommand)]
        cmd: ReviewSub,
    },
    /// Inspect or initialize configuration
    Config {
        #[command(subcommand)]
        cmd: ConfigSub,
    },
    /// Launch local HTTP/SSE web workbench (loopback only)
    Gui(GuiCmd),
    /// Start native stdio MCP App server
    Mcp,
    /// Update managed native binary from GitHub Releases
    Update,
    /// Self-update installed ~/.local/bin/assay binary from a local source checkout
    SelfUpdate(self_update::SelfUpdateArgs),
    /// Internal background translation worker (detached from CLI)
    #[command(hide = true)]
    TranslateWorker(TranslateWorkerCmd),
}

#[derive(Debug, Args)]
struct ReplayCmd {
    /// Local JSON file path, external log URL, or external log ID
    input: String,
    /// Named [sources.<name>] provider (auto-detected from URL when omitted)
    #[arg(long)]
    source: Option<String>,
    /// Profile passed to external source provider (e.g. dev)
    #[arg(long)]
    profile: Option<String>,
    /// Named [targets.<name>] provider
    #[arg(long)]
    target: Option<String>,
    /// Explicit inference base URL (alternative to --target)
    #[arg(long)]
    base_url: Option<String>,
    /// Explicit Bearer API key
    #[arg(long)]
    api_key: Option<String>,
    /// Env var holding API key
    #[arg(long)]
    api_key_env: Option<String>,
    /// Override inference path (default /v1/responses or /v1/chat/completions)
    #[arg(long)]
    path: Option<String>,
    /// Replace instructions/system prompt from inline string
    #[arg(long)]
    instructions: Option<String>,
    /// Replace instructions/system prompt from file
    #[arg(long)]
    instructions_file: Option<PathBuf>,
    /// Override request body field by dot path (KEY=VALUE, repeatable)
    #[arg(long = "body-set")]
    body_set: Vec<String>,
    /// Delete request body field by dot path (repeatable)
    #[arg(long = "body-del")]
    body_del: Vec<String>,
    /// Replace first user message text
    #[arg(long)]
    input_text: Option<String>,
    /// Extra HTTP header (KEY=VALUE, repeatable)
    #[arg(long = "header")]
    headers: Vec<String>,
    /// Extra Responses body.metadata entry (KEY=VALUE, repeatable)
    #[arg(long = "metadata")]
    metadata: Vec<String>,
    /// Stream response via SSE
    #[arg(long)]
    stream: bool,
    /// Print constructed request body without sending network traffic
    #[arg(long)]
    dry_run: bool,
    /// Total attempt count (default 1)
    #[arg(long, default_value_t = 1)]
    retries: usize,
    /// Delay between retries in milliseconds
    #[arg(long, default_value_t = 1000)]
    retry_delay_ms: u64,
    /// Title for the saved experiment record
    #[arg(long)]
    title: Option<String>,
    /// Bind saved experiment to a conversation ID
    #[arg(long)]
    conversation_id: Option<String>,
    /// Rationale recorded on candidate/run
    #[arg(long, default_value = "")]
    rationale: String,
    /// Write JSON output to file
    #[arg(short, long)]
    out: Option<PathBuf>,
}

#[derive(Debug, Args)]
struct ImportCmd {
    /// Local JSON file path, external log URL, or external log ID
    input: String,
    #[arg(long)]
    source: Option<String>,
    #[arg(long)]
    profile: Option<String>,
    #[arg(long)]
    title: Option<String>,
    #[arg(long)]
    conversation_id: Option<String>,
    #[arg(long = "label")]
    labels: Vec<String>,
}

#[derive(Debug, Args)]
struct ListCmd {
    #[arg(long)]
    conversation_id: Option<String>,
    #[arg(long, default_value_t = 25)]
    limit: usize,
}

#[derive(Debug, Args)]
struct ShowCmd {
    experiment_id: String,
}

#[derive(Debug, Subcommand)]
enum CandidateSub {
    /// Create a candidate prompt revision (queues non-blocking background translation)
    Create(Box<CandidateCreateCmd>),
    /// List candidates of an experiment
    List { experiment_id: String },
    /// Mark a candidate as the adopted (promotable) revision for an experiment
    Adopt {
        experiment_id: String,
        candidate: String,
    },
    /// Mark an experiment as discarded (hides from promotable diff view without deleting history)
    Discard { experiment_id: String },
    /// Restore a discarded experiment back to active promotable status
    Restore { experiment_id: String },
}

#[derive(Debug, Args)]
struct CandidateCreateCmd {
    experiment_id: String,
    #[arg(long)]
    label: String,
    /// Optional repository-relative file path this candidate is intended to land in
    #[arg(long)]
    target_file: Option<String>,
    /// Optional GitHub pull request URL to auto-generate per-file diff anchor links
    #[arg(long)]
    pr_url: Option<String>,
    #[arg(long)]
    parent: Option<String>,
    #[arg(long)]
    instructions: Option<String>,
    #[arg(long)]
    instructions_file: Option<PathBuf>,
    #[arg(long = "body-set")]
    body_set: Vec<String>,
    #[arg(long = "body-del")]
    body_del: Vec<String>,
    #[arg(long)]
    input_text: Option<String>,
    #[arg(long, default_value = "")]
    rationale: String,
    #[arg(long)]
    rationale_file: Option<PathBuf>,
    /// Optional per-hunk note or source link (KEY=TEXT, repeatable; KEY can be 1, L13, or tool name)
    #[arg(long = "hunk-note")]
    hunk_notes: Vec<String>,
    /// Optional per-hunk repository-relative file path (KEY=PATH, repeatable; KEY can be 1, L13, tool name, or *)
    #[arg(long = "hunk-file")]
    hunk_files: Vec<String>,
    /// Explicitly record a no-change / reverted revision matching baseline (no file edits to land)
    #[arg(long)]
    no_change: bool,
    /// Wait synchronously for translation instead of running in background
    #[arg(long)]
    sync_translate: bool,
}

#[derive(Debug, Subcommand)]
enum ScenarioSub {
    /// Create a scenario with optional input overrides and assertions
    Create(ScenarioCreateCmd),
}

#[derive(Debug, Args)]
struct ScenarioCreateCmd {
    experiment_id: String,
    #[arg(long)]
    label: String,
    #[arg(long)]
    input_text: Option<String>,
    /// Scenario-only JSON body overrides (DOT.PATH=JSON_OR_STRING, repeatable; never shown in candidate diff)
    #[arg(long = "body-set")]
    body_set: Vec<String>,
    /// Scenario-only JSON body deletions (DOT.PATH, repeatable; never shown in candidate diff)
    #[arg(long = "body-del")]
    body_del: Vec<String>,
    /// Scenario-only runtime instructions substring replacement (OLD=>NEW, repeatable; never shown in candidate diff)
    #[arg(long = "instructions-replace")]
    instructions_replace: Vec<String>,
    #[arg(long = "assert-tool-called")]
    assert_tool_called: Vec<String>,
    #[arg(long = "assert-tool-not-called")]
    assert_tool_not_called: Vec<String>,
    #[arg(long = "assert-text-contains")]
    assert_text_contains: Vec<String>,
    #[arg(long = "assert-text-not-contains")]
    assert_text_not_contains: Vec<String>,
}

#[derive(Debug, Args)]
struct RunCmd {
    experiment_id: String,
    #[arg(long, default_value = "baseline")]
    candidate: String,
    #[arg(long)]
    scenario: Option<String>,
    #[arg(long)]
    target: Option<String>,
    #[arg(long)]
    base_url: Option<String>,
    #[arg(long)]
    api_key: Option<String>,
    #[arg(long)]
    api_key_env: Option<String>,
    #[arg(long)]
    path: Option<String>,
    #[arg(long = "header")]
    headers: Vec<String>,
    #[arg(long = "metadata")]
    metadata: Vec<String>,
    #[arg(long)]
    stream: bool,
    #[arg(long)]
    dry_run: bool,
    #[arg(long, default_value_t = 1)]
    retries: usize,
    #[arg(long, default_value_t = 1)]
    repeat: usize,
}

#[derive(Debug, Args)]
struct ContinueCmd {
    experiment_id: String,
    parent_run_id: String,
    /// JSON file containing array of tool results
    #[arg(long)]
    tool_results: PathBuf,
    /// Optional JSON file with top-level context patch fields
    #[arg(long)]
    context_patch: Option<PathBuf>,
    #[arg(long)]
    target: Option<String>,
    #[arg(long)]
    base_url: Option<String>,
    #[arg(long)]
    api_key: Option<String>,
    #[arg(long)]
    api_key_env: Option<String>,
    #[arg(long, default_value = "")]
    rationale: String,
    #[arg(long = "assert-tool-called")]
    assert_tool_called: Vec<String>,
    #[arg(long = "assert-tool-not-called")]
    assert_tool_not_called: Vec<String>,
    #[arg(long = "assert-text-contains")]
    assert_text_contains: Vec<String>,
    #[arg(long = "assert-text-not-contains")]
    assert_text_not_contains: Vec<String>,
    #[arg(long)]
    stream: bool,
    #[arg(long)]
    dry_run: bool,
}

#[derive(Debug, Args)]
struct DiffCmd {
    experiment_id: String,
    #[arg(long)]
    candidate: Option<String>,
    /// Trigger translation synchronously before printing
    #[arg(long)]
    translate: bool,
}

#[derive(Debug, Subcommand)]
enum ReviewSub {
    List { experiment_id: String },
    Add(ReviewAddCmd),
}

#[derive(Debug, Args)]
struct ReviewAddCmd {
    experiment_id: String,
    #[arg(long)]
    candidate: String,
    #[arg(long, default_value = "hunk_1")]
    hunk: String,
    #[arg(long)]
    body: String,
    #[arg(long, default_value = "comment")]
    intent: String,
}

#[derive(Debug, Subcommand)]
enum ConfigSub {
    /// Show resolved config paths and configured providers (secrets redacted)
    Show,
    /// Validate config.toml syntax and provider declarations
    Check,
}

#[derive(Debug, Args)]
struct GuiCmd {
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    #[arg(long, default_value_t = 18420)]
    port: u16,
}

#[derive(Debug, Args)]
struct TranslateWorkerCmd {
    #[arg(long)]
    experiment: String,
    #[arg(long)]
    retry_failed: bool,
}

#[tokio::main]
async fn main() {
    let raw_args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if let Some(result) = updater::internal_command(&raw_args) {
        if let Err(err) = result {
            eprintln!("assay: {err}");
            std::process::exit(1);
        }
        return;
    }
    updater::on_start(&raw_args);

    let cli = Cli::parse();
    if let Err(err) = run(cli).await {
        eprintln!("assay: {err}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    let paths = AssayPaths::resolve(cli.config.as_deref(), cli.data_dir.as_deref());
    let config = AssayConfig::load_optional(&paths.config_file)?;
    let store = AssayStore::open(&paths.db_file)?;

    match cli.command {
        Commands::Replay(cmd) => handle_replay(*cmd, &paths, &config, &store).await,
        Commands::Import(cmd) => handle_import(cmd, &config, &store),
        Commands::List(cmd) => {
            let items = store.list_experiments(cmd.conversation_id.as_deref(), cmd.limit)?;
            println!("{}", serde_json::to_string_pretty(&items)?);
            Ok(())
        }
        Commands::Show(cmd) => {
            let detail = store.get_experiment_detail(&cmd.experiment_id)?;
            println!("{}", serde_json::to_string_pretty(&detail)?);
            Ok(())
        }
        Commands::Candidate { cmd } => handle_candidate(cmd, &paths, &config, &store).await,
        Commands::Scenario { cmd } => handle_scenario(cmd, &store),
        Commands::Run(cmd) => handle_run(*cmd, &config, &store).await,
        Commands::Continue(cmd) => handle_continue(*cmd, &config, &store).await,
        Commands::Diff(cmd) => handle_diff(cmd, &config, &store).await,
        Commands::Review { cmd } => handle_review(cmd, &store),
        Commands::Config { cmd } => handle_config(cmd, &paths, &config),
        Commands::Gui(cmd) => {
            let state = AppState::new(store, config);
            eprintln!(
                "Assay workbench listening at http://{}:{}",
                cmd.host, cmd.port
            );
            serve(state, &cmd.host, cmd.port).await?;
            Ok(())
        }
        Commands::Mcp => {
            let server = McpServer::new(store, config)
                .with_mcp_app_html_path(paths.data_dir.join("mcp-app.html"));
            server.run_stdio().await
        }
        Commands::Update => updater::update_now(),
        Commands::SelfUpdate(args) => self_update::run_self_update(&args, &paths.data_dir),
        Commands::TranslateWorker(cmd) => {
            if let Some(tcfg) = &config.translate {
                let _ =
                    translate_experiment_now(&store, tcfg, &cmd.experiment, cmd.retry_failed).await;
            }
            Ok(())
        }
    }
}

async fn handle_replay(
    cmd: ReplayCmd,
    paths: &AssayPaths,
    config: &AssayConfig,
    store: &AssayStore,
) -> Result<()> {
    let (baseline, source_meta, source_name) = fetch_source_request(
        config,
        &cmd.input,
        cmd.source.as_deref(),
        cmd.profile.as_deref(),
    )?;

    let mut patch = build_patch_from_flags(
        cmd.instructions,
        cmd.instructions_file,
        &cmd.body_set,
        &cmd.body_del,
        cmd.input_text,
        &cmd.headers,
        &cmd.metadata,
    )?;

    // Inject source default replay session header when both session_header and default_replay_session_id are configured
    let mut replay_session_id: Option<String> = None;
    if let Some(sname) = source_name.as_deref()
        && let Some(prov) = config.sources.get(sname)
    {
        if let Some(hdr) = prov.session_header.as_deref().filter(|s| !s.is_empty())
            && let Some(existing) = patch.headers.get(hdr)
        {
            replay_session_id = Some(existing.clone());
        } else if let Some(sid) = &prov.default_replay_session_id {
            replay_session_id = Some(sid.clone());
            if let Some(hdr) = prov.session_header.as_deref().filter(|s| !s.is_empty()) {
                patch
                    .headers
                    .entry(hdr.to_string())
                    .or_insert_with(|| sid.clone());
            }
        }
    }

    let target = resolve_target(
        config,
        cmd.target.as_deref(),
        cmd.base_url.as_deref(),
        cmd.api_key.as_deref(),
        cmd.api_key_env.as_deref(),
    )?;

    let exec = execute_replay(
        &baseline,
        &target,
        &ReplayOptions {
            path_override: cmd.path.clone(),
            stream: cmd.stream,
            dry_run: cmd.dry_run,
            retries: cmd.retries,
            retry_delay_ms: cmd.retry_delay_ms,
            patch: patch.clone(),
            ..Default::default()
        },
    )
    .await?;

    if cmd.dry_run {
        let out_str = serde_json::to_string_pretty(&json!({
            "dry_run": true,
            "url": exec.request_url,
            "body": exec.request_body
        }))?;
        if let Some(p) = cmd.out {
            fs::write(p, &out_str)?;
        }
        println!("{out_str}");
        return Ok(());
    }

    let now = now_iso();
    let exp_id = new_id("exp");
    let title = cmd
        .title
        .unwrap_or_else(|| format!("Replay · {}", baseline.model));
    let exp = Experiment {
        id: exp_id.clone(),
        title,
        conversation_id: cmd.conversation_id.clone(),
        labels: BTreeMap::new(),
        source: source_meta,
        baseline: baseline.clone(),
        created_at: now.clone(),
        updated_at: now.clone(),
    };
    store.insert_experiment(&exp)?;

    let has_patch = patch.instructions.is_some()
        || !patch.body_set.is_empty()
        || !patch.body_del.is_empty()
        || patch.input_text.is_some();

    let (cand_id, cand_label) = if has_patch {
        let cid = new_id("cand");
        let mut persisted_patch = patch.clone();
        persisted_patch.kind = assay_core::CandidateKind::Replay;
        persisted_patch
            .headers
            .retain(|k, _| !assay_core::is_sensitive_header_name(k));
        store.insert_candidate(&Candidate {
            id: cid.clone(),
            experiment_id: exp_id.clone(),
            label: "replay".to_string(),
            parent_id: None,
            patch: persisted_patch,
            rationale: cmd.rationale.clone(),
            created_at: now.clone(),
        })?;
        if let Some(tcfg) = &config.translate {
            let queued = queue_experiment_hunks(store, &exp_id, &tcfg.model, false)?;
            if queued > 0 {
                spawn_background_translate_worker(paths, &exp_id, false);
            }
        }
        (cid, "replay".to_string())
    } else {
        ("baseline".to_string(), "baseline".to_string())
    };

    let obs_source = target.observe_source.as_deref().or(source_name.as_deref());
    let obs_profile = target.observe_profile.as_deref().or(cmd.profile.as_deref());
    let observer_url = resolve_observer_url(
        config,
        obs_source,
        obs_profile,
        None,
        replay_session_id.as_deref(),
    );

    let run = RunRecord {
        id: new_id("run"),
        experiment_id: exp_id.clone(),
        candidate_id: cand_id,
        candidate_label: cand_label,
        scenario_id: Some("original".to_string()),
        scenario_label: Some("原始输入".to_string()),
        batch_id: Some(new_id("batch")),
        parent_run_id: None,
        target_name: target.name,
        model: exec
            .request_body
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or(&baseline.model)
            .to_string(),
        status: exec.status,
        latency_ms: exec.latency_ms,
        observer_url,
        rationale: (!cmd.rationale.is_empty()).then_some(cmd.rationale),
        summary: exec.summary,
        assertions: exec.assertions,
        error: exec.error,
        request_json: exec.request_body,
        response_json: exec.response_body,
        created_at: now,
    };
    store.insert_run(&run)?;

    let out_str = serde_json::to_string_pretty(&json!({
        "experiment_id": exp_id,
        "run": run
    }))?;
    if let Some(p) = cmd.out {
        fs::write(p, &out_str)?;
    }
    println!("{out_str}");
    Ok(())
}

fn handle_import(cmd: ImportCmd, config: &AssayConfig, store: &AssayStore) -> Result<()> {
    let (baseline, source_meta, _) = fetch_source_request(
        config,
        &cmd.input,
        cmd.source.as_deref(),
        cmd.profile.as_deref(),
    )?;
    let now = now_iso();
    let exp_id = new_id("exp");
    let mut labels = BTreeMap::new();
    for pair in &cmd.labels {
        if let Some((k, v)) = pair.split_once('=') {
            labels.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    let exp = Experiment {
        id: exp_id.clone(),
        title: cmd
            .title
            .unwrap_or_else(|| format!("Experiment · {}", baseline.model)),
        conversation_id: cmd.conversation_id,
        labels,
        source: source_meta,
        baseline,
        created_at: now.clone(),
        updated_at: now,
    };
    store.insert_experiment(&exp)?;
    println!("{}", serde_json::to_string_pretty(&exp)?);
    Ok(())
}

async fn handle_candidate(
    cmd: CandidateSub,
    paths: &AssayPaths,
    config: &AssayConfig,
    store: &AssayStore,
) -> Result<()> {
    match cmd {
        CandidateSub::Create(c) => {
            let c = *c;
            let _ = store.get_experiment(&c.experiment_id)?;
            if c.no_change
                && (c.parent.is_some()
                    || c.instructions.is_some()
                    || c.instructions_file.is_some()
                    || !c.body_set.is_empty()
                    || !c.body_del.is_empty()
                    || c.input_text.is_some())
            {
                return Err(AssayError::Validation(
                    "--no-change cannot be combined with --parent, --instructions, --instructions-file, --body-set, --body-del, or --input-text"
                        .into(),
                ));
            }
            let mut patch = build_patch_from_flags(
                c.instructions,
                c.instructions_file,
                &c.body_set,
                &c.body_del,
                c.input_text,
                &[],
                &[],
            )?;
            patch.kind = assay_core::CandidateKind::Change;
            let prior_cands = if c.no_change {
                store.list_candidates(&c.experiment_id)?
            } else {
                Vec::new()
            };
            patch.target_file = c
                .target_file
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    prior_cands
                        .iter()
                        .rev()
                        .find_map(|cand| cand.patch.target_file.clone())
                });
            patch.pr_url = match c
                .pr_url
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            {
                Some(raw) => {
                    let valid = assay_core::diff::sanitize_http_url(&raw).ok_or_else(|| {
                        AssayError::Validation(format!(
                            "invalid --pr-url '{raw}': must be an http:// or https:// URL"
                        ))
                    })?;
                    Some(valid)
                }
                None => prior_cands
                    .iter()
                    .rev()
                    .find_map(|cand| cand.patch.pr_url.clone()),
            };
            patch.hunk_notes = parse_kv_pairs(&c.hunk_notes)?;
            patch.hunk_files = parse_kv_pairs(&c.hunk_files)?;
            let rationale = if let Some(path) = c.rationale_file {
                fs::read_to_string(path)?
            } else {
                c.rationale
            };
            let resolved_parent_id = if let Some(ref pref) = c.parent {
                Some(store.find_candidate(&c.experiment_id, pref)?.id)
            } else {
                None
            };
            let cand = Candidate {
                id: new_id("cand"),
                experiment_id: c.experiment_id.clone(),
                label: c.label,
                parent_id: resolved_parent_id,
                patch,
                rationale,
                created_at: now_iso(),
            };
            store.insert_candidate(&cand)?;

            let mut translation_queued = 0usize;
            if let Some(tcfg) = &config.translate {
                translation_queued =
                    queue_experiment_hunks(store, &c.experiment_id, &tcfg.model, false)?;
                if translation_queued > 0 {
                    if c.sync_translate {
                        let _ =
                            translate_experiment_now(store, tcfg, &c.experiment_id, false).await;
                    } else {
                        spawn_background_translate_worker(paths, &c.experiment_id, false);
                    }
                }
            }

            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "candidate": cand,
                    "translation_queued": translation_queued
                }))?
            );
            Ok(())
        }
        CandidateSub::List { experiment_id } => {
            let list = store.list_candidates(&experiment_id)?;
            println!("{}", serde_json::to_string_pretty(&list)?);
            Ok(())
        }
        CandidateSub::Adopt {
            experiment_id,
            candidate,
        } => {
            let (status, adopted) = store.set_experiment_adoption(
                &experiment_id,
                Some(assay_core::AdoptionStatus::Active),
                Some(Some(candidate)),
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "experiment_id": experiment_id,
                    "adoption_status": status,
                    "adopted_candidate_id": adopted
                }))?
            );
            Ok(())
        }
        CandidateSub::Discard { experiment_id } => {
            let (status, adopted) = store.set_experiment_adoption(
                &experiment_id,
                Some(assay_core::AdoptionStatus::Discarded),
                None,
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "experiment_id": experiment_id,
                    "adoption_status": status,
                    "adopted_candidate_id": adopted
                }))?
            );
            Ok(())
        }
        CandidateSub::Restore { experiment_id } => {
            let (status, adopted) = store.set_experiment_adoption(
                &experiment_id,
                Some(assay_core::AdoptionStatus::Active),
                None,
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "experiment_id": experiment_id,
                    "adoption_status": status,
                    "adopted_candidate_id": adopted
                }))?
            );
            Ok(())
        }
    }
}

fn handle_scenario(cmd: ScenarioSub, store: &AssayStore) -> Result<()> {
    match cmd {
        ScenarioSub::Create(c) => {
            let _ = store.get_experiment(&c.experiment_id)?;
            let mut assertions = Vec::new();
            for n in c.assert_tool_called {
                assertions.push(AssertionSpec::ToolCalled { name: n });
            }
            for n in c.assert_tool_not_called {
                assertions.push(AssertionSpec::ToolNotCalled { name: n });
            }
            for s in c.assert_text_contains {
                assertions.push(AssertionSpec::TextContains { substring: s });
            }
            for s in c.assert_text_not_contains {
                assertions.push(AssertionSpec::TextNotContains { substring: s });
            }
            let scenario = Scenario {
                id: new_id("scn"),
                experiment_id: c.experiment_id,
                label: c.label,
                input_patch: CandidatePatch {
                    input_text: c.input_text,
                    body_set: parse_kv_json_pairs(&c.body_set)?,
                    body_del: c.body_del,
                    instructions_replace: parse_replace_pairs(&c.instructions_replace)?,
                    ..Default::default()
                },
                assertions,
                created_at: now_iso(),
            };
            store.insert_scenario(&scenario)?;
            println!("{}", serde_json::to_string_pretty(&scenario)?);
            Ok(())
        }
    }
}

async fn handle_run(cmd: RunCmd, config: &AssayConfig, store: &AssayStore) -> Result<()> {
    let exp = store.get_experiment(&cmd.experiment_id)?;
    let (cand_id, cand_label, base_request, cand_patch) = if cmd.candidate == "baseline" {
        (
            "baseline".to_string(),
            "baseline".to_string(),
            exp.baseline.clone(),
            CandidatePatch::default(),
        )
    } else {
        let all_candidates = store.list_candidates(&cmd.experiment_id)?;
        let c = store.find_candidate(&cmd.experiment_id, &cmd.candidate)?;
        let (parent_req, _) = resolve_candidate_base_request(&exp.baseline, &all_candidates, &c)?;
        (c.id, c.label, parent_req, c.patch)
    };

    let scenario = if let Some(ref sref) = cmd.scenario {
        let found = store
            .list_scenarios(&cmd.experiment_id)?
            .into_iter()
            .find(|s| s.id == *sref || s.label == *sref)
            .ok_or_else(|| AssayError::NotFound(format!("scenario '{sref}' not found")))?;
        Some(found)
    } else {
        None
    };

    let mut combined_patch = cand_patch;
    let mut assertions = Vec::new();
    if let Some(ref scn) = scenario {
        if scn.input_patch.input_text.is_some() {
            combined_patch.input_text = scn.input_patch.input_text.clone();
        }
        for (k, v) in &scn.input_patch.body_set {
            combined_patch.body_set.insert(k.clone(), v.clone());
        }
        combined_patch
            .body_del
            .extend(scn.input_patch.body_del.iter().cloned());
        combined_patch
            .instructions_replace
            .extend(scn.input_patch.instructions_replace.iter().cloned());
        assertions = scn.assertions.clone();
    }

    let mut extra_headers = parse_kv_pairs(&cmd.headers)?;
    let extra_metadata = parse_kv_json_pairs(&cmd.metadata)?;
    let target = resolve_target(
        config,
        cmd.target.as_deref(),
        cmd.base_url.as_deref(),
        cmd.api_key.as_deref(),
        cmd.api_key_env.as_deref(),
    )?;
    let obs_source = target.observe_source.as_deref();
    let obs_profile = target.observe_profile.as_deref();
    let obs_prov = obs_source.and_then(|name| config.sources.get(name));
    let session_hdr = obs_prov
        .and_then(|s| s.session_header.as_deref())
        .filter(|s| !s.is_empty());
    let replay_session_id = session_hdr
        .and_then(|hdr| extra_headers.get(hdr).cloned())
        .or_else(|| obs_prov.and_then(|s| s.default_replay_session_id.clone()));
    if let (Some(hdr), Some(sid)) = (session_hdr, replay_session_id.as_ref()) {
        extra_headers
            .entry(hdr.to_string())
            .or_insert_with(|| sid.clone());
    }
    let observer_url = resolve_observer_url(
        config,
        obs_source,
        obs_profile,
        None,
        replay_session_id.as_deref(),
    );

    let batch_id = new_id("batch");
    let mut runs = Vec::new();
    for _ in 0..cmd.repeat.max(1) {
        let exec = execute_replay(
            &base_request,
            &target,
            &ReplayOptions {
                path_override: cmd.path.clone(),
                stream: cmd.stream,
                dry_run: cmd.dry_run,
                retries: cmd.retries,
                retry_delay_ms: 1000,
                extra_headers: extra_headers.clone(),
                extra_metadata: extra_metadata.clone(),
                patch: combined_patch.clone(),
                assertions: assertions.clone(),
            },
        )
        .await?;
        if cmd.dry_run {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "dry_run": true,
                    "url": exec.request_url,
                    "body": exec.request_body
                }))?
            );
            return Ok(());
        }
        let run = RunRecord {
            id: new_id("run"),
            experiment_id: exp.id.clone(),
            candidate_id: cand_id.clone(),
            candidate_label: cand_label.clone(),
            scenario_id: scenario
                .as_ref()
                .map(|s| s.id.clone())
                .or_else(|| Some("original".to_string())),
            scenario_label: scenario
                .as_ref()
                .map(|s| s.label.clone())
                .or_else(|| Some("原始输入".to_string())),
            batch_id: Some(batch_id.clone()),
            parent_run_id: None,
            target_name: target.name.clone(),
            model: exec
                .request_body
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or(&exp.baseline.model)
                .to_string(),
            status: exec.status,
            latency_ms: exec.latency_ms,
            observer_url: exec.observer_url.or_else(|| observer_url.clone()),
            rationale: None,
            summary: exec.summary,
            assertions: exec.assertions,
            error: exec.error,
            request_json: exec.request_body,
            response_json: exec.response_body,
            created_at: now_iso(),
        };
        store.insert_run(&run)?;
        runs.push(run);
    }

    println!("{}", serde_json::to_string_pretty(&runs)?);
    Ok(())
}

async fn handle_continue(cmd: ContinueCmd, config: &AssayConfig, store: &AssayStore) -> Result<()> {
    let exp = store.get_experiment(&cmd.experiment_id)?;
    let parent = store.get_run(&cmd.parent_run_id)?;
    if parent.experiment_id != exp.id {
        return Err(AssayError::Validation(format!(
            "parent run '{}' belongs to experiment '{}', not '{}'",
            parent.id, parent.experiment_id, exp.id
        )));
    }
    let tool_results: Value = serde_json::from_str(&fs::read_to_string(&cmd.tool_results)?)?;
    let context_patch: Option<Value> = match &cmd.context_patch {
        Some(p) => Some(serde_json::from_str(&fs::read_to_string(p)?)?),
        None => None,
    };

    let cont_req = build_continuation_request(
        exp.baseline.api_kind,
        &parent.request_json,
        &parent.response_json,
        &tool_results,
        context_patch.as_ref(),
    )?;

    let target = resolve_target(
        config,
        cmd.target.as_deref().or(Some(parent.target_name.as_str())),
        cmd.base_url.as_deref(),
        cmd.api_key.as_deref(),
        cmd.api_key_env.as_deref(),
    )?;

    let mut assertions = Vec::new();
    for name in cmd.assert_tool_called {
        assertions.push(AssertionSpec::ToolCalled { name });
    }
    for name in cmd.assert_tool_not_called {
        assertions.push(AssertionSpec::ToolNotCalled { name });
    }
    for substring in cmd.assert_text_contains {
        assertions.push(AssertionSpec::TextContains { substring });
    }
    for substring in cmd.assert_text_not_contains {
        assertions.push(AssertionSpec::TextNotContains { substring });
    }

    let obs_source = target.observe_source.as_deref();
    let obs_profile = target.observe_profile.as_deref();
    let obs_prov = obs_source.and_then(|name| config.sources.get(name));
    let session_hdr = obs_prov
        .and_then(|s| s.session_header.as_deref())
        .filter(|s| !s.is_empty());
    let replay_session_id = obs_prov.and_then(|s| s.default_replay_session_id.clone());
    let mut cont_headers = BTreeMap::new();
    if let (Some(hdr), Some(sid)) = (session_hdr, replay_session_id.as_ref()) {
        cont_headers.insert(hdr.to_string(), sid.clone());
    }
    let observer_url = resolve_observer_url(
        config,
        obs_source,
        obs_profile,
        None,
        replay_session_id.as_deref(),
    );

    let exec = execute_replay(
        &cont_req,
        &target,
        &ReplayOptions {
            stream: cmd.stream,
            dry_run: cmd.dry_run,
            retries: 1,
            extra_headers: cont_headers,
            assertions,
            ..Default::default()
        },
    )
    .await?;

    if cmd.dry_run {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "dry_run": true,
                "url": exec.request_url,
                "body": exec.request_body
            }))?
        );
        return Ok(());
    }

    let run = RunRecord {
        id: new_id("run"),
        experiment_id: exp.id,
        candidate_id: parent.candidate_id,
        candidate_label: parent.candidate_label,
        scenario_id: parent.scenario_id,
        scenario_label: parent.scenario_label,
        batch_id: parent.batch_id,
        parent_run_id: Some(parent.id),
        target_name: target.name,
        model: cont_req.model,
        status: exec.status,
        latency_ms: exec.latency_ms,
        observer_url: exec.observer_url.or(observer_url),
        rationale: (!cmd.rationale.is_empty()).then_some(cmd.rationale),
        summary: exec.summary,
        assertions: exec.assertions,
        error: exec.error,
        request_json: exec.request_body,
        response_json: exec.response_body,
        created_at: now_iso(),
    };
    store.insert_run(&run)?;
    println!("{}", serde_json::to_string_pretty(&run)?);
    Ok(())
}

async fn handle_diff(cmd: DiffCmd, config: &AssayConfig, store: &AssayStore) -> Result<()> {
    if cmd.translate
        && let Some(tcfg) = &config.translate
    {
        let _ = queue_experiment_hunks(store, &cmd.experiment_id, &tcfg.model, true)?;
        let _ = translate_experiment_now(store, tcfg, &cmd.experiment_id, true).await;
    }
    let detail = store.get_experiment_detail(&cmd.experiment_id)?;
    let diffs: Vec<_> = detail
        .diffs
        .into_iter()
        .filter(|d| {
            cmd.candidate
                .as_deref()
                .is_none_or(|c| d.candidate_id == c || d.label == c)
        })
        .collect();
    for d in &diffs {
        println!(
            "=== {} (+{} -{}) ===",
            d.label, d.added_lines, d.removed_lines
        );
        if !d.rationale.is_empty() {
            println!("Rationale: {}", d.rationale);
        }
        for h in &d.hunks {
            let status = match h.translation_status {
                TranslationStatus::Ready => "translated",
                TranslationStatus::Pending => "pending",
                TranslationStatus::Failed => "failed",
            };
            let file_prefix = h
                .file_path
                .as_deref()
                .map(|p| format!("{p} · "))
                .unwrap_or_default();
            println!(
                "--- {} ({}L{} -> L{}, {}) ---",
                h.hunk_id, file_prefix, h.before_start, h.after_start, status
            );
            if h.translation_status == TranslationStatus::Ready {
                if !h.before_zh.is_empty() {
                    println!("- [ZH] {}", h.before_zh);
                }
                if !h.after_zh.is_empty() {
                    println!("+ [ZH] {}", h.after_zh);
                }
            }
            if !h.before.is_empty() {
                println!("- [EN] {}", h.before);
            }
            if !h.after.is_empty() {
                println!("+ [EN] {}", h.after);
            }
        }
    }
    Ok(())
}

fn handle_review(cmd: ReviewSub, store: &AssayStore) -> Result<()> {
    match cmd {
        ReviewSub::List { experiment_id } => {
            let list = store.list_reviews(&experiment_id)?;
            println!("{}", serde_json::to_string_pretty(&list)?);
            Ok(())
        }
        ReviewSub::Add(c) => {
            let intent = if c.intent == "changes" {
                ReviewIntent::Changes
            } else {
                ReviewIntent::Comment
            };
            let rev = ReviewComment {
                id: new_id("rev"),
                experiment_id: c.experiment_id,
                candidate_id: c.candidate,
                hunk_id: c.hunk,
                quote_en: String::new(),
                quote_zh: String::new(),
                body: c.body,
                intent,
                dispatched_to: Some("cli".to_string()),
                created_at: now_iso(),
            };
            store.insert_review(&rev)?;
            println!("{}", serde_json::to_string_pretty(&rev)?);
            Ok(())
        }
    }
}

fn handle_config(cmd: ConfigSub, paths: &AssayPaths, config: &AssayConfig) -> Result<()> {
    match cmd {
        ConfigSub::Show => {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "config_file": paths.config_file.display().to_string(),
                    "config_exists": paths.config_file.is_file(),
                    "db_file": paths.db_file.display().to_string(),
                    "translate_model": config.translate.as_ref().map(|t| &t.model),
                    "sources": config.sources.keys().collect::<Vec<_>>(),
                    "targets": config.targets.keys().collect::<Vec<_>>()
                }))?
            );
            Ok(())
        }
        ConfigSub::Check => {
            config.validate()?;
            println!("{}", json!({"ok": true}));
            Ok(())
        }
    }
}

fn build_patch_from_flags(
    instructions: Option<String>,
    instructions_file: Option<PathBuf>,
    body_set: &[String],
    body_del: &[String],
    input_text: Option<String>,
    headers: &[String],
    metadata: &[String],
) -> Result<CandidatePatch> {
    let inst = match (instructions, instructions_file) {
        (Some(s), _) => Some(s),
        (None, Some(path)) => Some(fs::read_to_string(path)?),
        (None, None) => None,
    };
    Ok(CandidatePatch {
        instructions: inst,
        body_set: parse_kv_json_pairs(body_set)?,
        body_del: body_del.to_vec(),
        input_text,
        headers: parse_kv_pairs(headers)?,
        metadata: parse_kv_json_pairs(metadata)?,
        hunk_notes: BTreeMap::new(),
        ..Default::default()
    })
}

fn parse_kv_pairs(pairs: &[String]) -> Result<BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    for item in pairs {
        let Some((k, v)) = item.split_once('=') else {
            return Err(AssayError::Validation(format!(
                "expected KEY=VALUE, got '{item}'"
            )));
        };
        map.insert(k.trim().to_string(), v.to_string());
    }
    Ok(map)
}

fn parse_kv_json_pairs(pairs: &[String]) -> Result<BTreeMap<String, Value>> {
    let mut map = BTreeMap::new();
    for item in pairs {
        let Some((k, v)) = item.split_once('=') else {
            return Err(AssayError::Validation(format!(
                "expected PATH=VALUE, got '{item}'"
            )));
        };
        map.insert(k.trim().to_string(), parse_cli_value(v));
    }
    Ok(map)
}

fn parse_replace_pairs(pairs: &[String]) -> Result<Vec<(String, String)>> {
    let mut out = Vec::with_capacity(pairs.len());
    for item in pairs {
        let Some((from, to)) = item.split_once("=>") else {
            return Err(AssayError::Validation(format!(
                "expected OLD=>NEW for --instructions-replace, got '{item}'"
            )));
        };
        if from.is_empty() {
            return Err(AssayError::Validation(
                "--instructions-replace OLD pattern cannot be empty".to_string(),
            ));
        }
        out.push((from.to_string(), to.to_string()));
    }
    Ok(out)
}
