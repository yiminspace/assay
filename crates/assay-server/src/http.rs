use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use assay_core::{
    AdoptionStatus, AssayConfig, AssayError, Result, ReviewComment, ReviewIntent, new_id, now_iso,
};
use assay_store::AssayStore;
use assay_translate::{queue_experiment_hunks, translate_experiment_now};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures_util::stream::Stream;
use include_dir::{Dir, include_dir};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;

use crate::build_review_handoff;

static SPA_UI: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/../../web/dist");

#[derive(Debug, Clone, Serialize)]
pub struct ServerEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub experiment_id: String,
}

#[derive(Clone)]
pub struct AppState {
    pub store: AssayStore,
    pub config: AssayConfig,
    pub events_tx: broadcast::Sender<ServerEvent>,
}

impl AppState {
    pub fn new(store: AssayStore, config: AssayConfig) -> Self {
        let (events_tx, _) = broadcast::channel(128);
        Self {
            store,
            config,
            events_tx,
        }
    }
}

pub fn build_router(state: AppState) -> Router {
    let shared = Arc::new(state);
    Router::new()
        .route("/api/health", get(api_health))
        .route("/api/experiments", get(api_list_experiments))
        .route("/api/experiments/{id}", get(api_get_experiment))
        .route(
            "/api/experiments/{id}/translate",
            post(api_translate_experiment),
        )
        .route("/api/experiments/{id}/adoption", post(api_set_adoption))
        .route("/api/experiments/{id}/reviews", post(api_create_review))
        .route("/api/reviews/{id}", delete(api_delete_review))
        .route("/api/runs/{id}", get(api_get_run))
        .route(
            "/api/conversations/{conv_id}/unpin/{exp_id}",
            post(api_unpin_experiment),
        )
        .route("/api/events", get(api_events))
        .fallback(serve_spa_asset)
        .with_state(shared)
}

fn validate_loopback(addr: SocketAddr) -> Result<()> {
    if !addr.ip().is_loopback() {
        return Err(AssayError::Validation(format!(
            "refusing to bind non-loopback address '{addr}'; Assay HTTP server is loopback-only"
        )));
    }
    Ok(())
}

pub async fn serve(state: AppState, host: &str, port: u16) -> Result<SocketAddr> {
    let addr: SocketAddr = format!("{host}:{port}")
        .parse()
        .map_err(|e| AssayError::Validation(format!("invalid bind address: {e}")))?;
    validate_loopback(addr)?;
    let listener = TcpListener::bind(addr).await?;
    let bound = listener.local_addr()?;
    let router = build_router(state);
    axum::serve(listener, router).await?;
    Ok(bound)
}

pub async fn bind_and_spawn(
    state: AppState,
    host: &str,
    port: u16,
) -> Result<(SocketAddr, tokio::task::JoinHandle<()>)> {
    let addr: SocketAddr = format!("{host}:{port}")
        .parse()
        .map_err(|e| AssayError::Validation(format!("invalid bind address: {e}")))?;
    validate_loopback(addr)?;
    let listener = TcpListener::bind(addr).await?;
    let bound = listener.local_addr()?;
    let router = build_router(state);
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok((bound, handle))
}

async fn api_health() -> Json<Value> {
    Json(json!({ "ok": true, "service": "assay" }))
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    conversation_id: Option<String>,
    limit: Option<usize>,
}

async fn api_list_experiments(
    State(state): State<Arc<AppState>>,
    Query(q): Query<ListQuery>,
) -> std::result::Result<Json<Value>, ApiErr> {
    let conv = q.conversation_id.as_deref().filter(|s| !s.is_empty());
    let items = state.store.list_experiments(conv, q.limit.unwrap_or(50))?;
    Ok(Json(json!({
        "experiments": items,
        "translation_configured": state.config.translate.is_some()
    })))
}

async fn api_get_experiment(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> std::result::Result<Json<Value>, ApiErr> {
    let detail = state.store.get_experiment_detail(&id)?;
    let has_pending = detail.diffs.iter().any(|d| {
        d.pending_translations > 0
            || d.baseline_diff
                .as_ref()
                .is_some_and(|b| b.pending_translations > 0)
    });
    if has_pending && let Some(tcfg) = state.config.translate.clone() {
        let store = state.store.clone();
        let tx = state.events_tx.clone();
        let exp_id = id.clone();
        tokio::spawn(async move {
            let changed = match translate_experiment_now(&store, &tcfg, &exp_id, false).await {
                Ok(n) => n > 0,
                Err(_) => true,
            };
            if changed {
                let _ = tx.send(ServerEvent {
                    kind: "translation_updated".to_string(),
                    experiment_id: exp_id,
                });
            }
        });
    }
    Ok(Json(serde_json::to_value(detail)?))
}

#[derive(Debug, Deserialize, Default)]
struct TranslateReq {
    #[serde(default)]
    force: bool,
}

async fn api_translate_experiment(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<TranslateReq>>,
) -> std::result::Result<Json<Value>, ApiErr> {
    let force = body.map(|b| b.force).unwrap_or(true);
    let Some(tcfg) = state.config.translate.clone() else {
        return Err(ApiErr(AssayError::Config(
            "translation model is not configured in config.toml".to_string(),
        )));
    };
    let queued = queue_experiment_hunks(&state.store, &id, &tcfg.model, force)?;
    let store = state.store.clone();
    let tx = state.events_tx.clone();
    let exp_id = id.clone();
    tokio::spawn(async move {
        let changed = match translate_experiment_now(&store, &tcfg, &exp_id, force).await {
            Ok(n) => n > 0,
            Err(_) => true,
        };
        if changed {
            let _ = tx.send(ServerEvent {
                kind: "translation_updated".to_string(),
                experiment_id: exp_id,
            });
        }
    });
    Ok(Json(json!({ "queued": queued, "experiment_id": id })))
}

#[derive(Debug, Deserialize)]
struct SetAdoptionReq {
    #[serde(default)]
    status: Option<AdoptionStatus>,
    #[serde(default)]
    adopted_candidate_id: Option<String>,
    #[serde(default)]
    clear_adopted_candidate: bool,
    #[serde(default)]
    conversation_id: Option<String>,
}

async fn api_set_adoption(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<SetAdoptionReq>,
) -> std::result::Result<Json<Value>, ApiErr> {
    let adopted_arg = if req.clear_adopted_candidate {
        Some(None)
    } else {
        req.adopted_candidate_id.map(Some)
    };
    let (status, adopted) = state
        .store
        .set_experiment_adoption(&id, req.status, adopted_arg)?;
    let detail = state.store.get_experiment_detail(&id)?;
    let conv_id = req
        .conversation_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let experiments = state.store.list_experiments(conv_id, 40)?;
    let _ = state.events_tx.send(ServerEvent {
        kind: "adoption_updated".to_string(),
        experiment_id: id,
    });
    Ok(Json(json!({
        "adoption_status": status,
        "adopted_candidate_id": adopted,
        "detail": detail,
        "experiments": experiments
    })))
}

#[derive(Debug, Deserialize)]
struct CreateReviewReq {
    candidate_id: String,
    hunk_id: String,
    #[serde(default)]
    quote_en: String,
    #[serde(default)]
    quote_zh: String,
    body: String,
    #[serde(default = "default_comment_intent")]
    intent: ReviewIntent,
    #[serde(default)]
    dispatched_to: Option<String>,
}

fn default_comment_intent() -> ReviewIntent {
    ReviewIntent::Comment
}

async fn api_create_review(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<CreateReviewReq>,
) -> std::result::Result<Json<Value>, ApiErr> {
    if req.body.trim().is_empty() {
        return Err(ApiErr(AssayError::Validation(
            "review body cannot be empty".to_string(),
        )));
    }
    let exp = state.store.get_experiment(&id)?;
    let cand_label = state
        .store
        .list_candidates(&id)?
        .into_iter()
        .find(|c| c.id == req.candidate_id || c.label == req.candidate_id)
        .map(|c| c.label)
        .unwrap_or_else(|| req.candidate_id.clone());

    let review = ReviewComment {
        id: new_id("rev"),
        experiment_id: id.clone(),
        candidate_id: req.candidate_id,
        hunk_id: req.hunk_id,
        quote_en: req.quote_en,
        quote_zh: req.quote_zh,
        body: req.body,
        intent: req.intent,
        dispatched_to: req.dispatched_to,
        created_at: now_iso(),
    };
    state.store.insert_review(&review)?;
    let handoff = build_review_handoff(&exp.title, &cand_label, &review);
    let _ = state.events_tx.send(ServerEvent {
        kind: "review_created".to_string(),
        experiment_id: id,
    });
    Ok(Json(json!({ "review": review, "handoff_text": handoff })))
}

async fn api_delete_review(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> std::result::Result<Json<Value>, ApiErr> {
    let exp_id = state.store.delete_review(&id)?;
    let detail = if let Some(ref eid) = exp_id {
        let _ = state.events_tx.send(ServerEvent {
            kind: "review_deleted".to_string(),
            experiment_id: eid.clone(),
        });
        Some(state.store.get_experiment_detail(eid)?)
    } else {
        None
    };
    Ok(Json(
        json!({ "deleted": exp_id.is_some(), "detail": detail }),
    ))
}

async fn api_get_run(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> std::result::Result<Json<Value>, ApiErr> {
    let detail = state.store.get_run_detail(&id)?;
    Ok(Json(serde_json::to_value(detail)?))
}

async fn api_unpin_experiment(
    State(state): State<Arc<AppState>>,
    AxumPath((conv_id, exp_id)): AxumPath<(String, String)>,
) -> std::result::Result<Json<Value>, ApiErr> {
    state
        .store
        .unpin_experiment_from_conversation(&conv_id, &exp_id)?;
    let items = state.store.list_experiments(Some(&conv_id), 50)?;
    Ok(Json(json!({ "experiments": items })))
}

async fn api_events(
    State(state): State<Arc<AppState>>,
) -> Sse<impl Stream<Item = std::result::Result<Event, Infallible>>> {
    let rx = state.events_tx.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|item| match item {
        Ok(ev) => serde_json::to_string(&ev)
            .ok()
            .map(|data| Ok(Event::default().event("assay").data(data))),
        Err(_) => None,
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

async fn serve_spa_asset(uri: axum::http::Uri) -> Response {
    let rel = uri.path().trim_start_matches('/');
    let path = if rel.is_empty() { "index.html" } else { rel };
    let file = SPA_UI
        .get_file(path)
        .or_else(|| SPA_UI.get_file("index.html"));
    match file {
        Some(f) => {
            let mime = guess_mime(f.path().to_str().unwrap_or("index.html"));
            (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, mime),
                    (header::CACHE_CONTROL, "no-store"),
                ],
                f.contents(),
            )
                .into_response()
        }
        None => (StatusCode::NOT_FOUND, "Assay frontend asset not built").into_response(),
    }
}

fn guess_mime(path: &str) -> &'static str {
    if path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if path.ends_with(".js") || path.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else if path.ends_with(".json") {
        "application/json; charset=utf-8"
    } else if path.ends_with(".png") {
        "image/png"
    } else if path.ends_with(".woff2") {
        "font/woff2"
    } else {
        "application/octet-stream"
    }
}

struct ApiErr(AssayError);

impl From<AssayError> for ApiErr {
    fn from(value: AssayError) -> Self {
        Self(value)
    }
}

impl From<serde_json::Error> for ApiErr {
    fn from(value: serde_json::Error) -> Self {
        Self(AssayError::Json(value))
    }
}

impl IntoResponse for ApiErr {
    fn into_response(self) -> Response {
        let code = match self.0 {
            AssayError::NotFound(_) => StatusCode::NOT_FOUND,
            AssayError::Validation(_) | AssayError::Config(_) => StatusCode::BAD_REQUEST,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (code, Json(json!({ "error": self.0.to_string() }))).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_loopback_bind_addresses() {
        assert!(validate_loopback("127.0.0.1:8080".parse().unwrap()).is_ok());
        assert!(validate_loopback("[::1]:8080".parse().unwrap()).is_ok());
        assert!(validate_loopback("0.0.0.0:8080".parse().unwrap()).is_err());
    }
}
