use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use assay_core::{
    AdoptionStatus, AssayError, AssertionOutcome, Candidate, CandidateDiffView, CandidateKind,
    CandidatePatch, CandidateTreeNode, CanonicalRequest, Experiment, ExperimentDetail,
    ExperimentSummary, ResponseSummary, Result, ReviewComment, ReviewIntent, RunDetail, RunRecord,
    Scenario, TranslationEntry, TranslationStatus, build_baseline_diff_snapshot,
    build_candidate_diff_view_against, extract_run_messages, now_iso,
    resolve_candidate_base_request,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::Value;

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS experiments (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    conversation_id TEXT,
    labels_json TEXT NOT NULL,
    source_json TEXT NOT NULL,
    baseline_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_experiments_conv
    ON experiments(conversation_id, updated_at DESC);

CREATE INDEX IF NOT EXISTS idx_experiments_updated
    ON experiments(updated_at DESC);

CREATE TABLE IF NOT EXISTS conversation_pins (
    conversation_id TEXT NOT NULL,
    experiment_id TEXT NOT NULL,
    pinned_at TEXT NOT NULL,
    PRIMARY KEY (conversation_id, experiment_id),
    FOREIGN KEY (experiment_id) REFERENCES experiments(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS candidates (
    id TEXT PRIMARY KEY,
    experiment_id TEXT NOT NULL,
    label TEXT NOT NULL,
    parent_id TEXT,
    patch_json TEXT NOT NULL,
    rationale TEXT NOT NULL,
    created_at TEXT NOT NULL,
    FOREIGN KEY (experiment_id) REFERENCES experiments(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_candidates_exp
    ON candidates(experiment_id, created_at ASC);

CREATE TABLE IF NOT EXISTS scenarios (
    id TEXT PRIMARY KEY,
    experiment_id TEXT NOT NULL,
    label TEXT NOT NULL,
    input_patch_json TEXT NOT NULL,
    assertions_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    FOREIGN KEY (experiment_id) REFERENCES experiments(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS runs (
    id TEXT PRIMARY KEY,
    experiment_id TEXT NOT NULL,
    candidate_id TEXT NOT NULL,
    candidate_label TEXT NOT NULL,
    scenario_id TEXT,
    scenario_label TEXT,
    batch_id TEXT,
    parent_run_id TEXT,
    target_name TEXT NOT NULL,
    model TEXT NOT NULL,
    status TEXT NOT NULL,
    latency_ms INTEGER NOT NULL,
    observer_url TEXT,
    rationale TEXT,
    summary_json TEXT NOT NULL,
    assertions_json TEXT NOT NULL,
    error TEXT,
    request_json TEXT NOT NULL,
    response_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    FOREIGN KEY (experiment_id) REFERENCES experiments(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_runs_exp
    ON runs(experiment_id, created_at DESC);

CREATE TABLE IF NOT EXISTS translation_cache (
    content_hash TEXT PRIMARY KEY,
    model TEXT NOT NULL,
    before_src TEXT NOT NULL,
    after_src TEXT NOT NULL,
    before_zh TEXT NOT NULL,
    after_zh TEXT NOT NULL,
    status TEXT NOT NULL,
    error TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS reviews (
    id TEXT PRIMARY KEY,
    experiment_id TEXT NOT NULL,
    candidate_id TEXT NOT NULL,
    hunk_id TEXT NOT NULL,
    quote_en TEXT NOT NULL,
    quote_zh TEXT NOT NULL,
    body TEXT NOT NULL,
    intent TEXT NOT NULL,
    dispatched_to TEXT,
    created_at TEXT NOT NULL,
    FOREIGN KEY (experiment_id) REFERENCES experiments(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_reviews_exp
    ON reviews(experiment_id, created_at DESC);

CREATE TABLE IF NOT EXISTS experiment_adoption (
    experiment_id TEXT PRIMARY KEY,
    status TEXT NOT NULL DEFAULT 'active',
    adopted_candidate_id TEXT,
    updated_at TEXT NOT NULL,
    FOREIGN KEY (experiment_id) REFERENCES experiments(id) ON DELETE CASCADE
);
"#;

struct ExperimentSummaryRow {
    id: String,
    title: String,
    conversation_id: Option<String>,
    labels_json: String,
    candidate_count: i64,
    run_count: i64,
    created_at: String,
    updated_at: String,
}

fn map_summary_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ExperimentSummaryRow> {
    Ok(ExperimentSummaryRow {
        id: r.get(0)?,
        title: r.get(1)?,
        conversation_id: r.get(2)?,
        labels_json: r.get(3)?,
        candidate_count: r.get(4)?,
        run_count: r.get(5)?,
        created_at: r.get(6)?,
        updated_at: r.get(7)?,
    })
}

#[derive(Debug, Clone)]
pub struct AssayStore {
    db_path: PathBuf,
}

impl AssayStore {
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self> {
        let db_path = db_path.as_ref().to_path_buf();
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let store = Self { db_path };
        let conn = store.conn()?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(sql_err)?;
        conn.execute_batch(SCHEMA_SQL).map_err(sql_err)?;
        // Idempotent migration for existing databases created before scenario_label/batch_id
        for stmt in [
            "ALTER TABLE runs ADD COLUMN scenario_label TEXT",
            "ALTER TABLE runs ADD COLUMN batch_id TEXT",
        ] {
            if let Err(err) = conn.execute(stmt, [])
                && !err
                    .to_string()
                    .to_lowercase()
                    .contains("duplicate column name")
            {
                return Err(sql_err(err));
            }
        }
        Ok(store)
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    fn conn(&self) -> Result<Connection> {
        let conn = Connection::open(&self.db_path).map_err(sql_err)?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(sql_err)?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(sql_err)?;
        Ok(conn)
    }

    pub fn insert_experiment(&self, exp: &Experiment) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO experiments (id, title, conversation_id, labels_json, source_json, baseline_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                exp.id,
                exp.title,
                exp.conversation_id,
                serde_json::to_string(&exp.labels)?,
                serde_json::to_string(&exp.source)?,
                serde_json::to_string(&exp.baseline)?,
                exp.created_at,
                exp.updated_at,
            ],
        )
        .map_err(sql_err)?;
        if let Some(conv_id) = &exp.conversation_id {
            conn.execute(
                "INSERT OR REPLACE INTO conversation_pins (conversation_id, experiment_id, pinned_at)
                 VALUES (?1, ?2, ?3)",
                params![conv_id, exp.id, exp.updated_at],
            )
            .map_err(sql_err)?;
        }
        Ok(())
    }

    pub fn pin_experiment_to_conversation(
        &self,
        conversation_id: &str,
        experiment_id: &str,
    ) -> Result<()> {
        let conn = self.conn()?;
        let now = now_iso();
        conn.execute(
            "INSERT OR REPLACE INTO conversation_pins (conversation_id, experiment_id, pinned_at)
             VALUES (?1, ?2, ?3)",
            params![conversation_id, experiment_id, now],
        )
        .map_err(sql_err)?;
        Ok(())
    }

    pub fn unpin_experiment_from_conversation(
        &self,
        conversation_id: &str,
        experiment_id: &str,
    ) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "DELETE FROM conversation_pins WHERE conversation_id = ?1 AND experiment_id = ?2",
            params![conversation_id, experiment_id],
        )
        .map_err(sql_err)?;
        Ok(())
    }

    pub fn touch_experiment(&self, experiment_id: &str) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "UPDATE experiments SET updated_at = ?1 WHERE id = ?2",
            params![now_iso(), experiment_id],
        )
        .map_err(sql_err)?;
        Ok(())
    }

    pub fn get_experiment(&self, experiment_id: &str) -> Result<Experiment> {
        let conn = self.conn()?;
        let row = conn
            .query_row(
                "SELECT id, title, conversation_id, labels_json, source_json, baseline_json, created_at, updated_at
                 FROM experiments WHERE id = ?1",
                params![experiment_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, String>(7)?,
                    ))
                },
            )
            .optional()
            .map_err(sql_err)?;
        let Some((id, title, conversation_id, labels_s, source_s, base_s, created_at, updated_at)) =
            row
        else {
            return Err(AssayError::NotFound(format!(
                "experiment '{experiment_id}' not found"
            )));
        };
        Ok(Experiment {
            id,
            title,
            conversation_id,
            labels: serde_json::from_str::<BTreeMap<String, String>>(&labels_s)?,
            source: serde_json::from_str::<Value>(&source_s)?,
            baseline: serde_json::from_str::<CanonicalRequest>(&base_s)?,
            created_at,
            updated_at,
        })
    }

    pub fn list_experiments(
        &self,
        conversation_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ExperimentSummary>> {
        let conn = self.conn()?;
        let limit_i = limit.clamp(1, 200) as i64;
        let rows: Vec<ExperimentSummaryRow> = if let Some(conv) = conversation_id {
            let mut stmt = conn
                .prepare(
                    "SELECT e.id, e.title, e.conversation_id, e.labels_json,
                            (SELECT COUNT(*) FROM candidates c WHERE c.experiment_id = e.id),
                            (SELECT COUNT(*) FROM runs r WHERE r.experiment_id = e.id),
                            e.created_at, e.updated_at
                     FROM experiments e
                     INNER JOIN conversation_pins p ON p.experiment_id = e.id
                     WHERE p.conversation_id = ?1
                     ORDER BY p.pinned_at DESC, e.updated_at DESC
                     LIMIT ?2",
                )
                .map_err(sql_err)?;
            let mapped = stmt
                .query_map(params![conv, limit_i], map_summary_row)
                .map_err(sql_err)?;
            mapped
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(sql_err)?
        } else {
            let mut stmt = conn
                .prepare(
                    "SELECT e.id, e.title, e.conversation_id, e.labels_json,
                            (SELECT COUNT(*) FROM candidates c WHERE c.experiment_id = e.id),
                            (SELECT COUNT(*) FROM runs r WHERE r.experiment_id = e.id),
                            e.created_at, e.updated_at
                     FROM experiments e
                     ORDER BY e.updated_at DESC
                     LIMIT ?1",
                )
                .map_err(sql_err)?;
            let mapped = stmt
                .query_map(params![limit_i], map_summary_row)
                .map_err(sql_err)?;
            mapped
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(sql_err)?
        };

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let tree_nodes = self.load_candidate_tree_nodes(&conn, &row.id)?;
            let (adoption_status, explicit_adopted) =
                Self::read_experiment_adoption(&conn, &row.id)?;
            let adopted_candidate_id =
                resolve_adopted_candidate_id_from_nodes(explicit_adopted, &tree_nodes);
            out.push(ExperimentSummary {
                id: row.id,
                title: row.title,
                conversation_id: row.conversation_id,
                labels: serde_json::from_str(&row.labels_json)?,
                candidate_count: row.candidate_count.max(0) as usize,
                run_count: row.run_count.max(0) as usize,
                adoption_status,
                adopted_candidate_id,
                candidates: tree_nodes,
                created_at: row.created_at,
                updated_at: row.updated_at,
            });
        }
        Ok(out)
    }

    fn read_experiment_adoption(
        conn: &Connection,
        experiment_id: &str,
    ) -> Result<(AdoptionStatus, Option<String>)> {
        let row = conn
            .query_row(
                "SELECT status, adopted_candidate_id FROM experiment_adoption WHERE experiment_id = ?1",
                params![experiment_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()
            .map_err(sql_err)?;
        let Some((status_s, adopted)) = row else {
            return Ok((AdoptionStatus::Active, None));
        };
        let status = match status_s.as_str() {
            "discarded" => AdoptionStatus::Discarded,
            _ => AdoptionStatus::Active,
        };
        Ok((status, adopted))
    }

    pub fn get_experiment_adoption(
        &self,
        experiment_id: &str,
    ) -> Result<(AdoptionStatus, Option<String>)> {
        let conn = self.conn()?;
        Self::read_experiment_adoption(&conn, experiment_id)
    }

    pub fn set_experiment_adoption(
        &self,
        experiment_id: &str,
        status: Option<AdoptionStatus>,
        adopted_candidate_id: Option<Option<String>>,
    ) -> Result<(AdoptionStatus, Option<String>)> {
        let mut conn = self.conn()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_err)?;

        let exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM experiments WHERE id = ?1",
                params![experiment_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql_err)?;
        if exists.is_none() {
            return Err(AssayError::NotFound(format!(
                "experiment '{experiment_id}' not found"
            )));
        }

        let (cur_status, cur_adopted) = Self::read_experiment_adoption(&tx, experiment_id)?;
        let next_status = status.unwrap_or(cur_status);
        let nodes = self.load_candidate_tree_nodes(&tx, experiment_id)?;

        let next_adopted = match adopted_candidate_id {
            Some(Some(ref cref)) => {
                let found = nodes
                    .iter()
                    .find(|n| n.id == *cref || n.label == *cref)
                    .ok_or_else(|| {
                        AssayError::NotFound(format!(
                            "candidate '{cref}' not found in experiment '{experiment_id}'"
                        ))
                    })?;
                if found.kind == CandidateKind::Replay {
                    return Err(AssayError::Validation(
                        "cannot adopt an ad-hoc replay candidate".to_string(),
                    ));
                }
                Some(found.id.clone())
            }
            Some(None) => None,
            None => cur_adopted,
        };

        let status_s = match next_status {
            AdoptionStatus::Active => "active",
            AdoptionStatus::Discarded => "discarded",
        };
        tx.execute(
            "INSERT INTO experiment_adoption (experiment_id, status, adopted_candidate_id, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(experiment_id) DO UPDATE SET
               status = excluded.status,
               adopted_candidate_id = excluded.adopted_candidate_id,
               updated_at = excluded.updated_at",
            params![experiment_id, status_s, next_adopted, now_iso()],
        )
        .map_err(sql_err)?;
        tx.commit().map_err(sql_err)?;

        Ok((
            next_status,
            resolve_adopted_candidate_id_from_nodes(next_adopted, &nodes),
        ))
    }

    fn load_candidate_tree_nodes(
        &self,
        conn: &Connection,
        experiment_id: &str,
    ) -> Result<Vec<CandidateTreeNode>> {
        let run_stats = self.candidate_run_stats(conn, experiment_id)?;
        let mut stmt = conn
            .prepare(
                "SELECT id, label, parent_id, patch_json
                 FROM candidates
                 WHERE experiment_id = ?1
                 ORDER BY created_at ASC",
            )
            .map_err(sql_err)?;
        let rows = stmt
            .query_map(params![experiment_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(sql_err)?;
        let mut out = Vec::new();
        for item in rows {
            let (id, label, parent_id, patch_s) = item.map_err(sql_err)?;
            let patch: CandidatePatch = serde_json::from_str(&patch_s).unwrap_or_default();
            let kind = if patch.kind == CandidateKind::Replay || label == "replay" {
                CandidateKind::Replay
            } else {
                CandidateKind::Change
            };
            let no_change =
                kind == CandidateKind::Change && parent_id.is_none() && patch.is_no_change();
            let (rc, pc, fc) = run_stats.get(&id).copied().unwrap_or((0, 0, 0));
            out.push(CandidateTreeNode {
                id,
                label,
                parent_id,
                kind,
                target_file: patch.target_file,
                no_change,
                run_count: rc,
                passed_count: pc,
                failed_count: fc,
            });
        }
        Ok(out)
    }

    fn candidate_run_stats(
        &self,
        conn: &Connection,
        experiment_id: &str,
    ) -> Result<HashMap<String, (usize, usize, usize)>> {
        let mut stmt = conn
            .prepare("SELECT candidate_id, status FROM runs WHERE experiment_id = ?1")
            .map_err(sql_err)?;
        let mut stats: HashMap<String, (usize, usize, usize)> = HashMap::new();
        let rows = stmt
            .query_map(params![experiment_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(sql_err)?;
        for item in rows {
            let (cid, status) = item.map_err(sql_err)?;
            let entry = stats.entry(cid).or_insert((0, 0, 0));
            entry.0 += 1;
            if status == "passed" {
                entry.1 += 1;
            } else if status == "failed" || status == "error" {
                entry.2 += 1;
            }
        }
        Ok(stats)
    }

    pub fn insert_candidate(&self, cand: &Candidate) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO candidates (id, experiment_id, label, parent_id, patch_json, rationale, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                cand.id,
                cand.experiment_id,
                cand.label,
                cand.parent_id,
                serde_json::to_string(&cand.patch)?,
                cand.rationale,
                cand.created_at,
            ],
        )
        .map_err(sql_err)?;
        self.touch_experiment(&cand.experiment_id)?;
        Ok(())
    }

    pub fn list_candidates(&self, experiment_id: &str) -> Result<Vec<Candidate>> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, experiment_id, label, parent_id, patch_json, rationale, created_at
                 FROM candidates WHERE experiment_id = ?1 ORDER BY created_at ASC",
            )
            .map_err(sql_err)?;
        let rows = stmt
            .query_map(params![experiment_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                ))
            })
            .map_err(sql_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, exp_id, label, parent_id, patch_s, rationale, created_at) =
                row.map_err(sql_err)?;
            out.push(Candidate {
                id,
                experiment_id: exp_id,
                label,
                parent_id,
                patch: serde_json::from_str::<CandidatePatch>(&patch_s)?,
                rationale,
                created_at,
            });
        }
        Ok(out)
    }

    pub fn find_candidate(&self, experiment_id: &str, id_or_label: &str) -> Result<Candidate> {
        let candidates = self.list_candidates(experiment_id)?;
        candidates
            .into_iter()
            .find(|c| c.id == id_or_label || c.label == id_or_label)
            .ok_or_else(|| {
                AssayError::NotFound(format!(
                    "candidate '{id_or_label}' not found in experiment '{experiment_id}'"
                ))
            })
    }

    pub fn insert_scenario(&self, scenario: &Scenario) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO scenarios (id, experiment_id, label, input_patch_json, assertions_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                scenario.id,
                scenario.experiment_id,
                scenario.label,
                serde_json::to_string(&scenario.input_patch)?,
                serde_json::to_string(&scenario.assertions)?,
                scenario.created_at,
            ],
        )
        .map_err(sql_err)?;
        self.touch_experiment(&scenario.experiment_id)?;
        Ok(())
    }

    pub fn list_scenarios(&self, experiment_id: &str) -> Result<Vec<Scenario>> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, experiment_id, label, input_patch_json, assertions_json, created_at
                 FROM scenarios WHERE experiment_id = ?1 ORDER BY created_at ASC",
            )
            .map_err(sql_err)?;
        let rows = stmt
            .query_map(params![experiment_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(sql_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, exp_id, label, patch_s, asserts_s, created_at) = row.map_err(sql_err)?;
            out.push(Scenario {
                id,
                experiment_id: exp_id,
                label,
                input_patch: serde_json::from_str(&patch_s)?,
                assertions: serde_json::from_str(&asserts_s)?,
                created_at,
            });
        }
        Ok(out)
    }

    pub fn insert_run(&self, run: &RunRecord) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO runs (id, experiment_id, candidate_id, candidate_label, scenario_id, scenario_label,
                               batch_id, parent_run_id, target_name, model, status, latency_ms, observer_url,
                               rationale, summary_json, assertions_json, error, request_json, response_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
            params![
                run.id,
                run.experiment_id,
                run.candidate_id,
                run.candidate_label,
                run.scenario_id,
                run.scenario_label,
                run.batch_id,
                run.parent_run_id,
                run.target_name,
                run.model,
                run.status,
                run.latency_ms as i64,
                run.observer_url,
                run.rationale,
                serde_json::to_string(&run.summary)?,
                serde_json::to_string(&run.assertions)?,
                run.error,
                serde_json::to_string(&run.request_json)?,
                serde_json::to_string(&run.response_json)?,
                run.created_at,
            ],
        )
        .map_err(sql_err)?;
        self.touch_experiment(&run.experiment_id)?;
        Ok(())
    }

    fn decode_run_row(r: RunRow) -> Result<RunRecord> {
        Ok(RunRecord {
            id: r.id,
            experiment_id: r.experiment_id,
            candidate_id: r.candidate_id,
            candidate_label: r.candidate_label,
            scenario_id: r.scenario_id,
            scenario_label: r.scenario_label,
            batch_id: r.batch_id,
            parent_run_id: r.parent_run_id,
            target_name: r.target_name,
            model: r.model,
            status: r.status,
            latency_ms: r.latency_ms.max(0) as u64,
            observer_url: r.observer_url,
            rationale: r.rationale,
            summary: serde_json::from_str::<ResponseSummary>(&r.summary_json)?,
            assertions: serde_json::from_str::<Vec<AssertionOutcome>>(&r.assertions_json)?,
            error: r.error,
            request_json: serde_json::from_str(&r.request_json)?,
            response_json: serde_json::from_str(&r.response_json)?,
            created_at: r.created_at,
        })
    }

    pub fn list_runs(&self, experiment_id: &str) -> Result<Vec<RunRecord>> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, experiment_id, candidate_id, candidate_label, scenario_id, scenario_label,
                        batch_id, parent_run_id, target_name, model, status, latency_ms, observer_url,
                        rationale, summary_json, assertions_json, error, request_json, response_json, created_at
                 FROM runs WHERE experiment_id = ?1 ORDER BY created_at DESC",
            )
            .map_err(sql_err)?;
        let rows = stmt
            .query_map(params![experiment_id], map_run_row)
            .map_err(sql_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(Self::decode_run_row(row.map_err(sql_err)?)?);
        }
        Ok(out)
    }

    pub fn list_child_runs(&self, parent_run_id: &str) -> Result<Vec<RunRecord>> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, experiment_id, candidate_id, candidate_label, scenario_id, scenario_label,
                        batch_id, parent_run_id, target_name, model, status, latency_ms, observer_url,
                        rationale, summary_json, assertions_json, error, request_json, response_json, created_at
                 FROM runs WHERE parent_run_id = ?1 ORDER BY created_at ASC",
            )
            .map_err(sql_err)?;
        let rows = stmt
            .query_map(params![parent_run_id], map_run_row)
            .map_err(sql_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(Self::decode_run_row(row.map_err(sql_err)?)?);
        }
        Ok(out)
    }

    pub fn get_run_detail(&self, run_id: &str) -> Result<RunDetail> {
        let run = self.get_run(run_id)?;
        let exp = self.get_experiment(&run.experiment_id)?;
        let messages =
            extract_run_messages(&run.request_json, &run.response_json, exp.baseline.api_kind);
        let continuations = self.list_child_runs(run_id)?;
        Ok(RunDetail {
            run,
            messages,
            continuations,
        })
    }

    pub fn get_run(&self, run_id: &str) -> Result<RunRecord> {
        let conn = self.conn()?;
        let row: Option<RunRow> = conn
            .query_row(
                "SELECT id, experiment_id, candidate_id, candidate_label, scenario_id, scenario_label,
                        batch_id, parent_run_id, target_name, model, status, latency_ms, observer_url,
                        rationale, summary_json, assertions_json, error, request_json, response_json, created_at
                 FROM runs WHERE id = ?1",
                params![run_id],
                map_run_row,
            )
            .optional()
            .map_err(sql_err)?;
        let Some(row) = row else {
            return Err(AssayError::NotFound(format!("run '{run_id}' not found")));
        };
        Self::decode_run_row(row)
    }

    pub fn upsert_translation(&self, entry: &TranslationEntry) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO translation_cache (content_hash, model, before_src, after_src, before_zh, after_zh, status, error, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(content_hash) DO UPDATE SET
               model = excluded.model,
               before_src = excluded.before_src,
               after_src = excluded.after_src,
               before_zh = excluded.before_zh,
               after_zh = excluded.after_zh,
               status = excluded.status,
               error = excluded.error,
               updated_at = excluded.updated_at",
            params![
                entry.content_hash,
                entry.model,
                entry.before_src,
                entry.after_src,
                entry.before_zh,
                entry.after_zh,
                status_to_str(entry.status),
                entry.error,
                entry.updated_at,
            ],
        )
        .map_err(sql_err)?;
        Ok(())
    }

    /// Insert a pending translation entry or update an existing non-ready entry,
    /// atomically preserving any row that has already transitioned to `ready`
    /// (and preserving `failed` rows unless `overwrite_failed` is true).
    pub fn queue_translation_if_not_ready(
        &self,
        entry: &TranslationEntry,
        overwrite_failed: bool,
    ) -> Result<bool> {
        let conn = self.conn()?;
        let sql = if overwrite_failed {
            "INSERT INTO translation_cache (content_hash, model, before_src, after_src, before_zh, after_zh, status, error, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(content_hash) DO UPDATE SET
               model = excluded.model,
               before_src = excluded.before_src,
               after_src = excluded.after_src,
               before_zh = excluded.before_zh,
               after_zh = excluded.after_zh,
               status = excluded.status,
               error = excluded.error,
               updated_at = excluded.updated_at
             WHERE translation_cache.status != 'ready'"
        } else {
            "INSERT INTO translation_cache (content_hash, model, before_src, after_src, before_zh, after_zh, status, error, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(content_hash) DO UPDATE SET
               model = excluded.model,
               before_src = excluded.before_src,
               after_src = excluded.after_src,
               before_zh = excluded.before_zh,
               after_zh = excluded.after_zh,
               status = excluded.status,
               error = excluded.error,
               updated_at = excluded.updated_at
             WHERE translation_cache.status = 'pending'"
        };
        let changed = conn
            .execute(
                sql,
                params![
                    entry.content_hash,
                    entry.model,
                    entry.before_src,
                    entry.after_src,
                    entry.before_zh,
                    entry.after_zh,
                    status_to_str(entry.status),
                    entry.error,
                    entry.updated_at,
                ],
            )
            .map_err(sql_err)?;
        Ok(changed > 0)
    }

    pub fn get_translations_map(
        &self,
        hashes: &[String],
    ) -> Result<HashMap<String, TranslationEntry>> {
        if hashes.is_empty() {
            return Ok(HashMap::new());
        }
        let conn = self.conn()?;
        let mut out = HashMap::new();
        let mut stmt = conn
            .prepare(
                "SELECT content_hash, model, before_src, after_src, before_zh, after_zh, status, error, updated_at
                 FROM translation_cache WHERE content_hash = ?1",
            )
            .map_err(sql_err)?;
        for hash in hashes {
            let row = stmt
                .query_row(params![hash], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, String>(8)?,
                    ))
                })
                .optional()
                .map_err(sql_err)?;
            if let Some((
                content_hash,
                model,
                before_src,
                after_src,
                before_zh,
                after_zh,
                status_s,
                error,
                updated_at,
            )) = row
            {
                out.insert(
                    content_hash.clone(),
                    TranslationEntry {
                        content_hash,
                        model,
                        before_src,
                        after_src,
                        before_zh,
                        after_zh,
                        status: str_to_status(&status_s),
                        error,
                        updated_at,
                    },
                );
            }
        }
        Ok(out)
    }

    pub fn insert_review(&self, review: &ReviewComment) -> Result<()> {
        let conn = self.conn()?;
        let intent_s = match review.intent {
            ReviewIntent::Comment => "comment",
            ReviewIntent::Changes => "changes",
        };
        conn.execute(
            "INSERT INTO reviews (id, experiment_id, candidate_id, hunk_id, quote_en, quote_zh, body, intent, dispatched_to, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                review.id,
                review.experiment_id,
                review.candidate_id,
                review.hunk_id,
                review.quote_en,
                review.quote_zh,
                review.body,
                intent_s,
                review.dispatched_to,
                review.created_at,
            ],
        )
        .map_err(sql_err)?;
        self.touch_experiment(&review.experiment_id)?;
        Ok(())
    }

    pub fn delete_review(&self, review_id: &str) -> Result<Option<String>> {
        let conn = self.conn()?;
        let exp_id: Option<String> = conn
            .query_row(
                "SELECT experiment_id FROM reviews WHERE id = ?1",
                params![review_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql_err)?;
        conn.execute("DELETE FROM reviews WHERE id = ?1", params![review_id])
            .map_err(sql_err)?;
        if let Some(ref eid) = exp_id {
            self.touch_experiment(eid)?;
        }
        Ok(exp_id)
    }

    pub fn list_reviews(&self, experiment_id: &str) -> Result<Vec<ReviewComment>> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, experiment_id, candidate_id, hunk_id, quote_en, quote_zh, body, intent, dispatched_to, created_at
                 FROM reviews WHERE experiment_id = ?1 ORDER BY created_at DESC",
            )
            .map_err(sql_err)?;
        let rows = stmt
            .query_map(params![experiment_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, Option<String>>(8)?,
                    r.get::<_, String>(9)?,
                ))
            })
            .map_err(sql_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (
                id,
                exp_id,
                candidate_id,
                hunk_id,
                quote_en,
                quote_zh,
                body,
                intent_s,
                dispatched_to,
                created_at,
            ) = row.map_err(sql_err)?;
            let intent = if intent_s == "changes" {
                ReviewIntent::Changes
            } else {
                ReviewIntent::Comment
            };
            out.push(ReviewComment {
                id,
                experiment_id: exp_id,
                candidate_id,
                hunk_id,
                quote_en,
                quote_zh,
                body,
                intent,
                dispatched_to,
                created_at,
            });
        }
        Ok(out)
    }

    pub fn get_experiment_detail(&self, experiment_id: &str) -> Result<ExperimentDetail> {
        let experiment = self.get_experiment(experiment_id)?;
        let candidates = self.list_candidates(experiment_id)?;
        let scenarios = self.list_scenarios(experiment_id)?;
        let runs = self.list_runs(experiment_id)?;
        let reviews = self.list_reviews(experiment_id)?;

        // Resolve each candidate's effective diff base (parent chain if parent_id is set, else experiment baseline)
        let mut resolved_bases: Vec<
            std::result::Result<(CanonicalRequest, Option<String>), String>,
        > = Vec::with_capacity(candidates.len());
        for cand in &candidates {
            match resolve_candidate_base_request(&experiment.baseline, &candidates, cand) {
                Ok(pair) => resolved_bases.push(Ok(pair)),
                Err(AssayError::NotFound(msg)) => resolved_bases.push(Err(msg)),
                Err(other) => return Err(other),
            }
        }

        // Collect all hunk hashes across candidates in one pass (including net baseline diffs for child candidates)
        let empty = HashMap::new();
        let mut hashes = Vec::new();
        let collect_ancestors = |cand: &Candidate| -> Vec<&Candidate> {
            let mut chain = Vec::new();
            let mut cur = cand
                .parent_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let mut seen = std::collections::HashSet::new();
            seen.insert(cand.id.as_str());
            while let Some(pref) = cur {
                let Some(parent) = candidates
                    .iter()
                    .find(|c| c.id == pref)
                    .or_else(|| candidates.iter().find(|c| c.label == pref))
                else {
                    break;
                };
                if !seen.insert(parent.id.as_str()) {
                    break;
                }
                chain.push(parent);
                cur = parent
                    .parent_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
            }
            chain.reverse();
            chain
        };
        for (cand, base_res) in candidates.iter().zip(resolved_bases.iter()) {
            if let Ok((base_req, base_label)) = base_res {
                let preview =
                    build_candidate_diff_view_against(base_req, cand, &empty, base_label.clone());
                for h in preview.hunks {
                    if !h.is_metadata_noise {
                        hashes.push(h.content_hash);
                    }
                }
                if base_label.is_some() {
                    let ancestors = collect_ancestors(cand);
                    let base_preview = build_baseline_diff_snapshot(
                        &experiment.baseline,
                        base_req,
                        &ancestors,
                        cand,
                        &empty,
                    );
                    for h in base_preview.hunks {
                        if !h.is_metadata_noise {
                            hashes.push(h.content_hash);
                        }
                    }
                }
            }
        }
        let translations = self.get_translations_map(&hashes)?;
        let diffs: Vec<CandidateDiffView> = candidates
            .iter()
            .zip(resolved_bases)
            .map(|(c, base_res)| match base_res {
                Ok((base_req, base_label)) => {
                    let mut view = build_candidate_diff_view_against(
                        &base_req,
                        c,
                        &translations,
                        base_label.clone(),
                    );
                    if base_label.is_some() {
                        let ancestors = collect_ancestors(c);
                        view.baseline_diff = Some(build_baseline_diff_snapshot(
                            &experiment.baseline,
                            &base_req,
                            &ancestors,
                            c,
                            &translations,
                        ));
                    }
                    view
                }
                Err(missing_msg) => CandidateDiffView {
                    candidate_id: c.id.clone(),
                    label: c.label.clone(),
                    kind: effective_candidate_kind(c),
                    target_file: c.patch.target_file.clone(),
                    target_file_url: None,
                    pr_url: c
                        .patch
                        .pr_url
                        .as_deref()
                        .and_then(assay_core::diff::sanitize_http_url),
                    parent_id: c.parent_id.clone(),
                    base_label: None,
                    rationale: c.rationale.clone(),
                    added_lines: 0,
                    removed_lines: 0,
                    total_lines: 0,
                    pending_translations: 0,
                    failed_translations: 0,
                    hunks: Vec::new(),
                    baseline_diff: None,
                    other_changes: vec![format!("父候选不可用（{missing_msg}）")],
                },
            })
            .collect();

        let (adoption_status, explicit_adopted) = self.get_experiment_adoption(experiment_id)?;
        let adopted_candidate_id = resolve_adopted_candidate_id(explicit_adopted, &candidates);

        Ok(ExperimentDetail {
            experiment,
            adoption_status,
            adopted_candidate_id,
            candidates,
            diffs,
            scenarios,
            runs,
            reviews,
        })
    }
}

fn effective_candidate_kind(c: &Candidate) -> CandidateKind {
    if c.patch.kind == CandidateKind::Replay || c.label == "replay" {
        CandidateKind::Replay
    } else {
        CandidateKind::Change
    }
}

fn resolve_adopted_candidate_id(
    explicit: Option<String>,
    candidates: &[Candidate],
) -> Option<String> {
    if let Some(cid) = explicit
        && candidates
            .iter()
            .any(|c| c.id == cid && effective_candidate_kind(c) == CandidateKind::Change)
    {
        return Some(cid);
    }
    candidates
        .iter()
        .rev()
        .find(|c| effective_candidate_kind(c) == CandidateKind::Change)
        .map(|c| c.id.clone())
}

fn resolve_adopted_candidate_id_from_nodes(
    explicit: Option<String>,
    nodes: &[CandidateTreeNode],
) -> Option<String> {
    if let Some(cid) = explicit
        && nodes
            .iter()
            .any(|n| n.id == cid && n.kind == CandidateKind::Change)
    {
        return Some(cid);
    }
    nodes
        .iter()
        .rev()
        .find(|n| n.kind == CandidateKind::Change)
        .map(|n| n.id.clone())
}

struct RunRow {
    id: String,
    experiment_id: String,
    candidate_id: String,
    candidate_label: String,
    scenario_id: Option<String>,
    scenario_label: Option<String>,
    batch_id: Option<String>,
    parent_run_id: Option<String>,
    target_name: String,
    model: String,
    status: String,
    latency_ms: i64,
    observer_url: Option<String>,
    rationale: Option<String>,
    summary_json: String,
    assertions_json: String,
    error: Option<String>,
    request_json: String,
    response_json: String,
    created_at: String,
}

fn map_run_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RunRow> {
    Ok(RunRow {
        id: r.get(0)?,
        experiment_id: r.get(1)?,
        candidate_id: r.get(2)?,
        candidate_label: r.get(3)?,
        scenario_id: r.get(4)?,
        scenario_label: r.get(5)?,
        batch_id: r.get(6)?,
        parent_run_id: r.get(7)?,
        target_name: r.get(8)?,
        model: r.get(9)?,
        status: r.get(10)?,
        latency_ms: r.get(11)?,
        observer_url: r.get(12)?,
        rationale: r.get(13)?,
        summary_json: r.get(14)?,
        assertions_json: r.get(15)?,
        error: r.get(16)?,
        request_json: r.get(17)?,
        response_json: r.get(18)?,
        created_at: r.get(19)?,
    })
}

fn status_to_str(status: TranslationStatus) -> &'static str {
    match status {
        TranslationStatus::Pending => "pending",
        TranslationStatus::Ready => "ready",
        TranslationStatus::Failed => "failed",
    }
}

fn str_to_status(raw: &str) -> TranslationStatus {
    match raw {
        "ready" => TranslationStatus::Ready,
        "failed" => TranslationStatus::Failed,
        _ => TranslationStatus::Pending,
    }
}

fn sql_err(err: rusqlite::Error) -> AssayError {
    AssayError::Storage(err.to_string())
}

#[cfg(test)]
mod tests {
    use assay_core::{ApiKind, CandidatePatch, new_id};
    use serde_json::json;
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn roundtrips_experiment_conversation_pins_and_translation_cache() {
        let dir = tempdir().unwrap();
        let store = AssayStore::open(dir.path().join("assay.db")).unwrap();
        let exp_id = new_id("exp");
        let exp = Experiment {
            id: exp_id.clone(),
            title: "Test Prompt Diff".into(),
            conversation_id: Some("conv_1".into()),
            labels: BTreeMap::from([("tag".into(), "demo".into())]),
            source: json!({"kind": "request"}),
            baseline: CanonicalRequest {
                api_kind: ApiKind::Responses,
                model: "gpt-test".into(),
                body: json!({"model": "gpt-test", "instructions": "Old rule", "input": []}),
                headers: BTreeMap::new(),
                source_ref: None,
                source_kind: Some("request".into()),
            },
            created_at: now_iso(),
            updated_at: now_iso(),
        };
        store.insert_experiment(&exp).unwrap();

        let conv_exps = store.list_experiments(Some("conv_1"), 10).unwrap();
        assert_eq!(conv_exps.len(), 1);
        assert_eq!(store.list_experiments(Some("conv_2"), 10).unwrap().len(), 0);

        let cand = Candidate {
            id: new_id("cand"),
            experiment_id: exp_id.clone(),
            label: "v1".into(),
            parent_id: None,
            patch: CandidatePatch {
                instructions: Some("New rule".into()),
                ..Default::default()
            },
            rationale: "Clarify rule".into(),
            created_at: now_iso(),
        };
        store.insert_candidate(&cand).unwrap();

        let detail = store.get_experiment_detail(&exp_id).unwrap();
        assert_eq!(detail.diffs.len(), 1);
        assert_eq!(detail.diffs[0].hunks.len(), 1);
        let hash = detail.diffs[0].hunks[0].content_hash.clone();

        store
            .upsert_translation(&TranslationEntry {
                content_hash: hash,
                model: "deepseek-v4.1-flash".into(),
                before_src: "Old rule".into(),
                after_src: "New rule".into(),
                before_zh: "旧规则".into(),
                after_zh: "新规则".into(),
                status: TranslationStatus::Ready,
                error: None,
                updated_at: now_iso(),
            })
            .unwrap();

        let detail2 = store.get_experiment_detail(&exp_id).unwrap();
        assert_eq!(
            detail2.diffs[0].hunks[0].translation_status,
            TranslationStatus::Ready
        );
        assert_eq!(detail2.diffs[0].hunks[0].after_zh, "新规则");
        assert_eq!(detail2.adoption_status, AdoptionStatus::Active);
        assert_eq!(
            detail2.adopted_candidate_id.as_deref(),
            Some(cand.id.as_str())
        );

        let cand2 = Candidate {
            id: new_id("cand"),
            experiment_id: exp_id.clone(),
            label: "v2".into(),
            parent_id: Some(cand.id.clone()),
            patch: CandidatePatch {
                instructions: Some("Newer rule".into()),
                target_file: Some("prompts/test.md".into()),
                ..Default::default()
            },
            rationale: "Refine rule".into(),
            created_at: now_iso(),
        };
        store.insert_candidate(&cand2).unwrap();

        // Defaults to latest change candidate (v2)
        let summaries = store.list_experiments(Some("conv_1"), 10).unwrap();
        assert_eq!(summaries[0].candidates.len(), 2);
        assert_eq!(
            summaries[0].candidates[1].parent_id.as_deref(),
            Some(cand.id.as_str())
        );
        assert_eq!(
            summaries[0].adopted_candidate_id.as_deref(),
            Some(cand2.id.as_str())
        );

        // Explicitly adopt v1, then discard & restore
        let (st, adopted) = store
            .set_experiment_adoption(
                &exp_id,
                Some(AdoptionStatus::Active),
                Some(Some(cand.id.clone())),
            )
            .unwrap();
        assert_eq!(st, AdoptionStatus::Active);
        assert_eq!(adopted.as_deref(), Some(cand.id.as_str()));

        let (st2, _) = store
            .set_experiment_adoption(&exp_id, Some(AdoptionStatus::Discarded), None)
            .unwrap();
        assert_eq!(st2, AdoptionStatus::Discarded);

        let (st3, adopted3) = store
            .set_experiment_adoption(&exp_id, Some(AdoptionStatus::Active), None)
            .unwrap();
        assert_eq!(st3, AdoptionStatus::Active);
        assert_eq!(adopted3.as_deref(), Some(cand.id.as_str()));

        // Ad-hoc replay candidates cannot be adopted
        let replay_cand = Candidate {
            id: new_id("cand"),
            experiment_id: exp_id.clone(),
            label: "replay".into(),
            parent_id: None,
            patch: CandidatePatch {
                kind: CandidateKind::Replay,
                instructions: Some("Replay probe".into()),
                ..Default::default()
            },
            rationale: String::new(),
            created_at: now_iso(),
        };
        store.insert_candidate(&replay_cand).unwrap();
        let err = store
            .set_experiment_adoption(
                &exp_id,
                Some(AdoptionStatus::Active),
                Some(Some(replay_cand.id)),
            )
            .unwrap_err();
        assert!(matches!(err, AssayError::Validation(_)));

        // No-change candidate (reverted to baseline) is marked `no_change: true` in tree summary
        let no_change_cand = Candidate {
            id: new_id("cand"),
            experiment_id: exp_id.clone(),
            label: "v3 · revert to baseline".into(),
            parent_id: None,
            patch: CandidatePatch {
                target_file: Some("prompts/test.md".into()),
                ..Default::default()
            },
            rationale: "Drop edit in v3".into(),
            created_at: now_iso(),
        };
        store.insert_candidate(&no_change_cand).unwrap();
        let summaries2 = store.list_experiments(Some("conv_1"), 10).unwrap();
        let nc_node = summaries2[0]
            .candidates
            .iter()
            .find(|n| n.id == no_change_cand.id)
            .unwrap();
        assert!(nc_node.no_change);
        assert!(
            !summaries2[0]
                .candidates
                .iter()
                .find(|n| n.id == cand.id)
                .unwrap()
                .no_change
        );
    }

    #[test]
    fn queue_translation_if_not_ready_preserves_ready_and_respects_overwrite_failed() {
        let dir = tempdir().unwrap();
        let store = AssayStore::open(dir.path().join("assay.db")).unwrap();

        let pending_entry = |hash: &str| TranslationEntry {
            content_hash: hash.into(),
            model: "test-model".into(),
            before_src: "Old".into(),
            after_src: "New".into(),
            before_zh: String::new(),
            after_zh: String::new(),
            status: TranslationStatus::Pending,
            error: None,
            updated_at: now_iso(),
        };

        // Brand-new entry is inserted.
        assert!(
            store
                .queue_translation_if_not_ready(&pending_entry("h_ready"), false)
                .unwrap()
        );

        // Transition to Ready, then attempt concurrent pending re-queue (both false and true).
        store
            .upsert_translation(&TranslationEntry {
                content_hash: "h_ready".into(),
                model: "test-model".into(),
                before_src: "Old".into(),
                after_src: "New".into(),
                before_zh: "旧".into(),
                after_zh: "新".into(),
                status: TranslationStatus::Ready,
                error: None,
                updated_at: now_iso(),
            })
            .unwrap();
        assert!(
            !store
                .queue_translation_if_not_ready(&pending_entry("h_ready"), false)
                .unwrap()
        );
        assert!(
            !store
                .queue_translation_if_not_ready(&pending_entry("h_ready"), true)
                .unwrap()
        );
        let map = store.get_translations_map(&["h_ready".into()]).unwrap();
        assert_eq!(map["h_ready"].status, TranslationStatus::Ready);
        assert_eq!(map["h_ready"].before_zh, "旧");
        assert_eq!(map["h_ready"].after_zh, "新");

        // Failed row is preserved when overwrite_failed=false, and reset when overwrite_failed=true.
        store
            .upsert_translation(&TranslationEntry {
                content_hash: "h_failed".into(),
                model: "test-model".into(),
                before_src: "Old".into(),
                after_src: "New".into(),
                before_zh: String::new(),
                after_zh: String::new(),
                status: TranslationStatus::Failed,
                error: Some("boom".into()),
                updated_at: now_iso(),
            })
            .unwrap();
        assert!(
            !store
                .queue_translation_if_not_ready(&pending_entry("h_failed"), false)
                .unwrap()
        );
        assert!(
            store
                .queue_translation_if_not_ready(&pending_entry("h_failed"), true)
                .unwrap()
        );
        let map2 = store.get_translations_map(&["h_failed".into()]).unwrap();
        assert_eq!(map2["h_failed"].status, TranslationStatus::Pending);
        assert_eq!(map2["h_failed"].error, None);
    }
}
