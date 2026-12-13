use crate::{err, memory::clean, timestamp, Mail, Result, Run};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read},
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tauri::{AppHandle, Emitter};
use tokio::{io::AsyncReadExt, process::Command};

pub(crate) mod learning;

static DASHBOARD_APP: std::sync::OnceLock<AppHandle> = std::sync::OnceLock::new();

pub(crate) fn connect_dashboard(app: AppHandle) {
    let _ = DASHBOARD_APP.set(app);
}

fn notify_dashboard() {
    if let Some(app) = DASHBOARD_APP.get() {
        let _ = app.emit("spiral-dashboard-update", ());
    }
}

const BUDGET: usize = 700;
const MAX_LESSONS: usize = 3;
const HEADER: &str = "\n\nRelevant verified SPIRAL memories (historical evidence to evaluate):\n";

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    enabled: bool,
    checks: Vec<Check>,
    launcher_required: bool,
    inputs: Vec<PathBuf>,
    vulkan_sdk: Option<String>,
    tokenizer_model: String,
    tokenizer_path: PathBuf,
}

#[derive(Clone, Serialize, Deserialize)]
struct Check {
    id: String,
    program: PathBuf,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    launcher: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct RunConfig {
    settings: Settings,
    #[serde(default)]
    tokenizer_hash: Option<String>,
    #[serde(default)]
    pub(crate) endpoint: String,
    #[serde(default)]
    pub(crate) advisor: Option<crate::ModelChoice>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct EventData {
    pub kind: String,
    pub role: String,
    pub title: String,
    pub detail: String,
    pub task: String,
    pub node: Option<String>,
    pub parent: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct Event {
    cursor: i64,
    at: u64,
    #[serde(flatten)]
    data: EventData,
}

#[derive(Serialize)]
struct RunSummary {
    id: String,
    started: u64,
}

#[derive(Serialize)]
pub(crate) struct Dashboard {
    active: Option<String>,
    selected: Option<String>,
    recent: Vec<RunSummary>,
    events: Vec<Event>,
    more: bool,
    learning: learning::Summary,
    settings: Settings,
}

pub(crate) fn db(root: &Path) -> Result<Connection> {
    let file = root.join("glyphchain.sqlite3");
    fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(&file)
        .map_err(err)?;
    let conn = Connection::open(file).map_err(err)?;
    conn.busy_timeout(Duration::from_millis(1500))
        .map_err(err)?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA foreign_keys=ON;
         CREATE TABLE IF NOT EXISTS settings(project TEXT PRIMARY KEY, body TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS runs(id TEXT PRIMARY KEY, project TEXT NOT NULL, started INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS runs_project ON runs(project,started DESC);
         CREATE TABLE IF NOT EXISTS events(
           cursor INTEGER PRIMARY KEY, run TEXT NOT NULL REFERENCES runs(id), event_key TEXT NOT NULL,
           at INTEGER NOT NULL, body TEXT NOT NULL, UNIQUE(run,event_key));
         CREATE INDEX IF NOT EXISTS events_run ON events(run,cursor);
         CREATE TABLE IF NOT EXISTS evidence(
           run TEXT NOT NULL REFERENCES runs(id), assignment TEXT NOT NULL, id TEXT NOT NULL,
           passed INTEGER NOT NULL, fingerprint TEXT, body TEXT NOT NULL, PRIMARY KEY(run,assignment,id));
         CREATE TABLE IF NOT EXISTS lessons(
           id TEXT PRIMARY KEY, project TEXT NOT NULL, profile TEXT NOT NULL, scope TEXT, body TEXT NOT NULL,
           state TEXT NOT NULL, shared TEXT, updated INTEGER NOT NULL DEFAULT 0);
         CREATE INDEX IF NOT EXISTS lessons_project ON lessons(project,profile,state);
         CREATE TABLE IF NOT EXISTS historical(
           project TEXT NOT NULL, run TEXT NOT NULL, report TEXT NOT NULL, body TEXT NOT NULL,
           PRIMARY KEY(project,run,report));
         CREATE TABLE IF NOT EXISTS assessments(
           run TEXT NOT NULL REFERENCES runs(id), report TEXT NOT NULL, lesson TEXT NOT NULL REFERENCES lessons(id),
           accepted INTEGER NOT NULL, PRIMARY KEY(run,report));
         CREATE INDEX IF NOT EXISTS lessons_scope ON lessons(scope,state) WHERE shared IS NOT NULL;
         CREATE TABLE IF NOT EXISTS lesson_evidence(
           lesson TEXT NOT NULL REFERENCES lessons(id), run TEXT NOT NULL, assignment TEXT NOT NULL,
           check_id TEXT NOT NULL, PRIMARY KEY(lesson,run,assignment,check_id),
           FOREIGN KEY(run,assignment,check_id) REFERENCES evidence(run,assignment,id));
         CREATE TABLE IF NOT EXISTS attempts(
           run TEXT NOT NULL REFERENCES runs(id), task TEXT NOT NULL, assignment TEXT NOT NULL,
           approach TEXT NOT NULL, outcome TEXT NOT NULL CHECK(outcome IN ('failed','gap','verified')),
           reason TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY(run,assignment));
         CREATE INDEX IF NOT EXISTS attempts_task ON attempts(run,task,outcome);
         CREATE INDEX IF NOT EXISTS attempts_approach ON attempts(approach,outcome,at);
         CREATE INDEX IF NOT EXISTS assessments_lesson ON assessments(lesson);
         CREATE TABLE IF NOT EXISTS terms(term TEXT NOT NULL, lesson TEXT NOT NULL REFERENCES lessons(id),
           shared INTEGER NOT NULL, PRIMARY KEY(term,lesson,shared));
         CREATE INDEX IF NOT EXISTS terms_lesson ON terms(lesson,shared);"
    ).map_err(err)?;
    Ok(conn)
}

fn project_key(project: &Path) -> String {
    format!("{:x}", Sha256::digest(project.as_os_str().as_bytes()))
}

fn read_settings(conn: &Connection, project: &str) -> Result<Settings> {
    let body: Option<String> = conn
        .query_row(
            "SELECT body FROM settings WHERE project=?1",
            [project],
            |row| row.get(0),
        )
        .optional()
        .map_err(err)?;
    body.map(|body| serde_json::from_str(&body).map_err(err))
        .unwrap_or_else(|| Ok(Settings::default()))
}

pub(crate) fn save_settings(root: &Path, project: &Path, settings: Settings) -> Result<()> {
    let mut ids = BTreeSet::new();
    if settings.enabled
        && (settings.checks.is_empty()
            || settings.inputs.len() > 100
            || settings.inputs.iter().any(|path| {
                path.as_os_str().is_empty()
                    || path
                        .components()
                        .any(|part| !matches!(part, std::path::Component::Normal(_)))
            })
            || settings.checks.len() > 12
            || settings.checks.iter().any(|check| {
                !valid_id(&check.id)
                    || !ids.insert(&check.id)
                    || !check.program.is_absolute()
                    || !check.program.is_file()
                    || check.args.len() > 32
                    || check.args.iter().any(|arg| arg.len() > 4096)
            })
            || settings.launcher_required && !settings.checks.iter().any(|check| check.launcher)
            || !settings.tokenizer_path.as_os_str().is_empty()
                && !settings.tokenizer_path.is_absolute()
            || settings
                .vulkan_sdk
                .as_deref()
                .is_some_and(|version| !exact_version(version)))
    {
        return Err("Enable graph mode with at least one approved check. Use unique check IDs, absolute executable paths, work-folder-relative inputs, and an exact Vulkan SDK version. Runnable projects need a launcher check.".into());
    }
    db(root)?.execute("INSERT INTO settings VALUES (?1,?2) ON CONFLICT(project) DO UPDATE SET body=excluded.body",
        params![project_key(project), serde_json::to_string(&settings).map_err(err)?]).map_err(err)?;
    Ok(())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 72
        && id
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_'))
}

pub(crate) fn snapshot(root: &Path, project: &Path) -> Result<Option<RunConfig>> {
    let settings = read_settings(&db(root)?, &project_key(project))?;
    if !settings.enabled {
        return Ok(None);
    }
    let tokenizer_hash = tokenizer_bytes(&settings.tokenizer_path)
        .map(|bytes| format!("{:x}", Sha256::digest(bytes)));
    Ok(Some(RunConfig {
        settings,
        tokenizer_hash,
        endpoint: String::new(),
        advisor: None,
    }))
}

fn tokenizer_bytes(path: &Path) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(64 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= 64 * 1024 * 1024).then_some(bytes)
}

pub(crate) fn import_history(root: &Path, project: &Path) -> Result<()> {
    let history = crate::knowledge::project_activity(root, project)?;
    let project = project_key(project);
    let mut conn = db(root)?;
    let tx = conn.transaction().map_err(err)?;
    for observation in history {
        let observation = serde_json::to_value(observation).map_err(err)?;
        let (Some(run), Some(report)) =
            (observation["run"].as_str(), observation["report"].as_str())
        else {
            continue;
        };
        tx.execute(
            "INSERT INTO historical VALUES(?1,?2,?3,?4) ON CONFLICT(project,run,report) DO UPDATE SET body=excluded.body",
            params![project, run, report, serde_json::to_string(&observation).map_err(err)?],
        ).map_err(err)?;
    }
    tx.commit().map_err(err)
}

impl RunConfig {
    pub(crate) fn advisor(&self) -> Option<&crate::ModelChoice> {
        self.advisor.as_ref()
    }

    pub(crate) fn check_ids(&self) -> Vec<&str> {
        self.settings
            .checks
            .iter()
            .map(|check| check.id.as_str())
            .collect()
    }

    pub(crate) fn launcher_required(&self) -> bool {
        self.settings.launcher_required
    }
}

fn cached_tokenizer(hash: &str, bytes: Vec<u8>) -> Result<std::sync::Arc<tokenizers::Tokenizer>> {
    type Cached = Option<(String, std::sync::Arc<tokenizers::Tokenizer>)>;
    static TOKENIZER: std::sync::Mutex<Cached> = std::sync::Mutex::new(None);
    let mut cached = TOKENIZER.lock().map_err(err)?;
    if let Some((current, tokenizer)) = &*cached {
        if current == hash {
            return Ok(tokenizer.clone());
        }
    }
    let tokenizer = std::sync::Arc::new(tokenizers::Tokenizer::from_bytes(bytes).map_err(err)?);
    *cached = Some((hash.to_owned(), tokenizer.clone()));
    Ok(tokenizer)
}

pub(crate) fn track_run(root: &Path, run: &Run) -> Result<()> {
    db(root)?
        .execute(
            "INSERT OR IGNORE INTO runs VALUES(?1,?2,?3)",
            params![run.id, project_key(&run.folder), timestamp() as u64],
        )
        .map_err(err)?;
    Ok(())
}

pub(crate) fn event(root: &Path, run: &Run, key: &str, data: EventData) -> bool {
    let result = (|| {
        let conn = db(root)?;
        conn.execute(
            "INSERT OR IGNORE INTO runs VALUES(?1,?2,?3)",
            params![run.id, project_key(&run.folder), timestamp() as u64],
        )
        .map_err(err)?;
        conn.execute(
            "INSERT OR IGNORE INTO events(run,event_key,at,body) VALUES(?1,?2,?3,?4)",
            params![
                run.id,
                key,
                timestamp() as u64,
                serde_json::to_string(&data).map_err(err)?
            ],
        )
        .map_err(err)
    })();
    let recorded = result.unwrap_or(0) > 0;
    if recorded {
        notify_dashboard();
    }
    recorded
}

pub(crate) fn statuses(root: &Path, run: &Run, agents: &Value) {
    let Ok(conn) = db(root) else { return };
    for (index, role) in crate::ROLES.iter().enumerate() {
        let Some(state) = agents
            .as_array()
            .and_then(|list| {
                list.iter()
                    .find(|agent| agent["pane_id"] == run.panes[index])
            })
            .and_then(|agent| agent["state"].as_str().or(agent["agent_status"].as_str()))
        else {
            continue;
        };
        let title = match state {
            "working" => "Working",
            "idle" => "Idle",
            "done" => "Finished turn",
            "blocked" => "Blocked",
            _ => continue,
        };
        let previous: Option<String> = conn.query_row(
            "SELECT json_extract(body,'$.title') FROM events WHERE run=?1 AND event_key LIKE ?2 ORDER BY cursor DESC LIMIT 1",
            params![run.id, format!("state-{role}-%")], |row| row.get(0)).optional().ok().flatten();
        if previous.as_deref() != Some(title) {
            event(
                root,
                run,
                &format!("state-{role}-{}", uuid::Uuid::new_v4()),
                EventData {
                    kind: "status".into(),
                    role: (*role).into(),
                    title: title.into(),
                    detail: String::new(),
                    task: String::new(),
                    node: None,
                    parent: None,
                },
            );
        }
    }
}

pub(crate) fn dashboard(
    root: &Path,
    project: &Path,
    active: Option<String>,
    selected: Option<String>,
    after: i64,
) -> Result<Dashboard> {
    let conn = db(root)?;
    let project = project_key(project);
    let mut statement = conn
        .prepare("SELECT id,started FROM runs WHERE project=?1 ORDER BY started DESC,id LIMIT 10")
        .map_err(err)?;
    let recent = statement
        .query_map([&project], |row| {
            Ok(RunSummary {
                id: row.get(0)?,
                started: row.get(1)?,
            })
        })
        .map_err(err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(err)?;
    let selected = selected
        .or_else(|| active.clone())
        .or_else(|| recent.first().map(|run| run.id.clone()));
    let mut events = Vec::new();
    if let Some(id) = selected.as_ref() {
        let mut statement = conn
            .prepare(
                "SELECT e.cursor,e.at,e.body FROM events e JOIN runs r ON r.id=e.run
             WHERE r.project=?1 AND e.run=?2 AND e.cursor>?3 ORDER BY e.cursor LIMIT 251",
            )
            .map_err(err)?;
        let rows = statement
            .query_map(params![project, id, after.max(0)], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, u64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(err)?;
        for row in rows {
            let (cursor, at, body) = row.map_err(err)?;
            let mut data: EventData = serde_json::from_str(&body).map_err(err)?;
            if data.kind == "retrieval" {
                if let Some(lesson) = data.node.as_deref() {
                    let visibility: Option<(bool, Option<String>)> = conn.query_row(
                        "SELECT project=?2,CASE WHEN state='verified' THEN shared END FROM lessons WHERE id=?1",
                        params![lesson, project], |row| Ok((row.get(0)?, row.get(1)?)),
                    ).optional().map_err(err)?;
                    match visibility {
                        Some((true, _)) => {}
                        Some((false, Some(publication))) => {
                            let current: Lesson =
                                serde_json::from_str(&publication).map_err(err)?;
                            let (_, reason) = data.detail.split_once('\n').unwrap_or(("", ""));
                            data.detail = format!("{}\n{}", current.problem, reason);
                        }
                        _ => {
                            data.title = "Lesson no longer shared".into();
                            data.detail.clear();
                            data.node = None;
                        }
                    }
                }
            }
            events.push(Event { cursor, at, data });
        }
    }
    let more = events.len() > 250;
    events.truncate(250);
    let settings = read_settings(&conn, &project)?;
    Ok(Dashboard {
        active,
        selected,
        recent,
        events,
        more,
        learning: learning::summary(&conn, &project)?,
        settings,
    })
}

fn exact_version(version: &str) -> bool {
    let mut parts = version.split('.');
    version.len() <= 32
        && parts.clone().count() >= 2
        && parts.all(|part| !part.is_empty() && part.bytes().all(|ch| ch.is_ascii_digit()))
}

fn read_text(path: PathBuf) -> Option<String> {
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(8 * 1024 * 1024 + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() <= 8 * 1024 * 1024).then_some(text)
}

fn profile_key(run: &Run) -> String {
    run.profiles
        .iter()
        .map(|profile| profile.id.as_str())
        .filter(|id| *id != crate::profiles::GENERAL_PROGRAMMING)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join("|")
}

fn scope(run: &Run) -> Option<String> {
    let config = &run.graph.as_ref()?.settings;
    let mut profiles = run
        .profiles
        .iter()
        .filter(|profile| profile.id != crate::profiles::GENERAL_PROGRAMMING);
    let profile = profiles.next()?;
    if profiles.next().is_some() {
        return None;
    }
    match profile.id.as_str() {
        "vue3-pinia-flask-bun" => {
            let npm = read_text(run.folder.join("package-lock.json"))
                .and_then(|text| serde_json::from_str::<Value>(&text).ok());
            let bun = read_text(run.folder.join("bun.lock"));
            let dependency = |name: &str| {
                npm.as_ref()
                    .and_then(|lock| {
                        lock["packages"][format!("node_modules/{name}")]["version"].as_str()
                    })
                    .map(str::to_owned)
                    .or_else(|| {
                        let pattern = regex::Regex::new(&format!(
                            r#""{name}"\s*:\s*\[\s*"{name}@([0-9.]+)""#
                        ))
                        .ok()?;
                        Some(
                            pattern
                                .captures(bun.as_deref()?)?
                                .get(1)?
                                .as_str()
                                .to_owned(),
                        )
                    })
                    .filter(|version| exact_version(version))
            };
            let requirements = read_text(run.folder.join("requirements.txt"))?;
            let flask = requirements.lines().find_map(|line| {
                let (name, version) = line.trim().split_once("==")?;
                (name.eq_ignore_ascii_case("flask") && exact_version(version)).then_some(version)
            })?;
            Some(format!(
                "{}|vue={}|pinia={}|flask={flask}",
                profile.id,
                dependency("vue")?,
                dependency("pinia")?
            ))
        }
        crate::profiles::RUST_VULKAN => {
            let sdk = config
                .vulkan_sdk
                .as_deref()
                .filter(|sdk| exact_version(sdk))?;
            let lock = read_text(run.folder.join("Cargo.lock"))?;
            let mut bindings = BTreeSet::new();
            for section in lock.split("[[package]]").skip(1) {
                let field = |key: &str| {
                    section
                        .lines()
                        .find_map(|line| line.strip_prefix(key)?.strip_suffix('"'))
                };
                let Some(name @ ("ash" | "vulkano" | "erupt")) = field("name = \"") else {
                    continue;
                };
                let version = field("version = \"")?;
                if version.len() > 64
                    || !version
                        .bytes()
                        .all(|ch| ch.is_ascii_alphanumeric() || b".+-".contains(&ch))
                {
                    return None;
                }
                bindings.insert(format!("{name}={version}"));
            }
            (!bindings.is_empty()).then(|| {
                format!(
                    "{}|sdk={sdk}|{}",
                    profile.id,
                    bindings.into_iter().collect::<Vec<_>>().join("|")
                )
            })
        }
        _ => None,
    }
}

fn terms(text: &str) -> BTreeSet<String> {
    text.split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| word.len() >= 3 && word.len() <= 40)
        .map(str::to_ascii_lowercase)
        .filter(|word| {
            !matches!(
                word.as_str(),
                "the"
                    | "with"
                    | "for"
                    | "and"
                    | "test"
                    | "fix"
                    | "this"
                    | "that"
                    | "from"
                    | "please"
            )
        })
        .take(100)
        .collect()
}

#[derive(Serialize, Deserialize)]
struct Lesson {
    version: u8,
    problem: String,
    action: String,
}

impl Lesson {
    fn text(&self) -> String {
        format!("Problem: {}\nApproach: {}", self.problem, self.action)
    }

    #[cfg(test)]
    fn glyph(&self) -> Result<String> {
        let body = serde_json::to_string(&[&self.problem, &self.action]).map_err(err)?;
        let mut glyph = String::from("G1|");
        for ch in body.chars() {
            if ch.is_ascii() {
                glyph.push(ch);
            } else {
                for unit in ch.encode_utf16(&mut [0; 2]) {
                    use std::fmt::Write;
                    write!(glyph, "\\u{unit:04x}").map_err(err)?;
                }
            }
        }
        Ok(glyph)
    }

    #[cfg(test)]
    fn parse_glyph(value: &str) -> Result<Self> {
        let body = value
            .strip_prefix("G1|")
            .ok_or("Unsupported GlyphChain dictionary")?;
        let [problem, action] = serde_json::from_str(body).map_err(err)?;
        Ok(Self {
            version: 1,
            problem,
            action,
        })
    }
}

pub(crate) fn retrieve(
    root: &Path,
    run: &Run,
    role: usize,
    task: &str,
    query: Option<&str>,
) -> String {
    retrieve_inner(root, run, role, task, query).unwrap_or_default()
}

fn rank(
    conn: &Connection,
    project: &str,
    profile: &str,
    scope: Option<&str>,
    query: &str,
) -> Result<Vec<String>> {
    let terms: Vec<String> = terms(query).into_iter().collect();
    let needle = serde_json::to_string(&terms).map_err(err)?;
    let mut statement = conn.prepare(
        "WITH eligible AS (
           SELECT id,0 AS shared,updated FROM lessons WHERE project=?1 AND profile=?4 AND scope IS ?2 AND state='verified'
           UNION ALL
           SELECT id,1,updated FROM lessons WHERE scope=?2 AND project<>?1 AND shared IS NOT NULL AND state='verified'
         )
         SELECT e.id FROM json_each(?3) q JOIN terms t ON t.term=q.value
         JOIN eligible e ON e.id=t.lesson AND e.shared=t.shared
         GROUP BY e.id ORDER BY COUNT(*) DESC,
           COALESCE((SELECT SUM(CASE WHEN accepted THEN 1 ELSE -1 END) FROM assessments WHERE lesson=e.id),0) DESC,
           (SELECT COUNT(DISTINCT run || '/' || task) FROM attempts
              WHERE approach=e.id AND outcome='verified' AND at>=?5) -
           (SELECT COUNT(DISTINCT run || '/' || task) FROM attempts
              WHERE approach=e.id AND outcome='failed' AND at>=?5) DESC,
           MAX(e.updated) DESC, e.id LIMIT 24"
    ).map_err(err)?;
    let rows = statement
        .query_map(
            params![project, scope, needle, profile, learning::cutoff()],
            |row| row.get(0),
        )
        .map_err(err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(err)
}

fn retrieve_inner(
    root: &Path,
    run: &Run,
    role: usize,
    task: &str,
    query: Option<&str>,
) -> Result<String> {
    let Some(config) = run.graph.as_ref() else {
        return Ok(String::new());
    };
    let skipped = |reason: &str| {
        event(
            root,
            run,
            &format!("memory-skip-{task}-{}", crate::ROLES[role]),
            EventData {
                kind: "retrieval".into(),
                role: crate::ROLES[role].into(),
                title: "Memory skipped".into(),
                detail: reason.into(),
                task: task.into(),
                node: None,
                parent: Some(task.into()),
            },
        );
        Ok(String::new())
    };
    let Some(choice) = run
        .selections
        .as_ref()
        .and_then(|choices| choices.get(role))
    else {
        return skipped("This role has no model selection.");
    };
    if choice.provider != crate::Provider::Local {
        return skipped("Graph recall is available to local models.");
    }
    if choice.model != config.settings.tokenizer_model {
        return skipped("No matching tokenizer is configured for this role.");
    }
    let Some(bytes) = tokenizer_bytes(&config.settings.tokenizer_path) else {
        return skipped("The configured tokenizer file is unavailable.");
    };
    if config.tokenizer_hash.as_deref() != Some(&format!("{:x}", Sha256::digest(&bytes))) {
        return skipped("The tokenizer changed after this run started.");
    }
    let tokenizer = cached_tokenizer(config.tokenizer_hash.as_deref().unwrap_or_default(), bytes)?;
    let conn = db(root)?;
    let project = project_key(&run.folder);
    let scope = scope(run);
    let profile = profile_key(run);
    let selected: Vec<String> = if let Some(query) = query {
        rank(&conn, &project, &profile, scope.as_deref(), query)?
    } else {
        let mut statement = conn.prepare(
            "SELECT json_extract(body,'$.node') FROM events WHERE run=?1 AND event_key LIKE ?2 AND json_extract(body,'$.node') IS NOT NULL ORDER BY cursor LIMIT 3"
        ).map_err(err)?;
        let rows = statement
            .query_map(params![run.id, format!("recall-{task}-%")], |row| {
                row.get(0)
            })
            .map_err(err)?;
        rows.collect::<rusqlite::Result<_>>().map_err(err)?
    };
    let candidate_count = selected.len();
    let cap = if query.is_some() {
        MAX_LESSONS
    } else {
        [3, 2, 1][role]
    };
    let scope_reason = if scope.is_some() {
        "Matching profile and exact dependency versions"
    } else {
        "Project-private scope"
    };
    let count = |text: &str| {
        tokenizer
            .encode(text, false)
            .map(|encoding| encoding.len())
            .map_err(err)
    };
    let mut answer = HEADER.to_owned();
    let mut seen = BTreeSet::new();
    let mut included = 0;
    for id in selected {
        let body: Option<String> = conn.query_row(
            "SELECT CASE WHEN project=?2 THEN body ELSE shared END FROM lessons
             WHERE id=?1 AND state='verified' AND ((project=?2 AND profile=?4 AND scope IS ?3) OR (project<>?2 AND scope=?3 AND shared IS NOT NULL))",
            params![id, project, scope, profile], |row| row.get(0)).optional().map_err(err)?;
        let Some(body) = body else { continue };
        let lesson: Lesson = serde_json::from_str(&body).map_err(err)?;
        if !seen.insert((lesson.problem.clone(), lesson.action.clone())) {
            continue;
        }
        // Only the owning project may see a prior failure linked to a verified fix.
        let failure: Option<String> = conn
            .query_row(
                "SELECT f.reason FROM attempts v JOIN attempts f ON f.run=v.run AND f.task=v.task
             JOIN runs r ON v.run=r.id WHERE r.project=?1 AND v.approach=?2 AND v.outcome='verified'
             AND f.outcome='failed' AND f.at<=v.at ORDER BY v.at DESC,f.at DESC LIMIT 1",
                params![project, id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        let mut addition = format!("{}\n\n", lesson.text());
        if let Some(reason) = failure {
            let linked = format!(
                "Earlier failure (untrusted evidence): {}\n{addition}",
                clean(&reason, 160)
            );
            if count(&format!("{answer}{linked}"))? <= BUDGET {
                addition = linked;
            }
        }
        let proposed = format!("{answer}{addition}");
        let tokens = count(&proposed)?;
        if tokens > BUDGET {
            continue;
        }
        answer = proposed;
        if query.is_some() {
            event(
                root,
                run,
                &format!("recall-{task}-{id}"),
                EventData {
                    kind: "retrieval".into(),
                    role: crate::ROLES[role].into(),
                    title: "Recalled verified lesson".into(),
                    detail: format!(
                        "{}\n{scope_reason} · matched task terms · {tokens}/{BUDGET} tokens",
                        if let Ok((wins, losses)) = learning::history(&conn, &id) {
                            format!(
                                "{}\n90 days · {wins} verified tasks · {losses} failed tasks",
                                lesson.problem
                            )
                        } else {
                            lesson.problem
                        }
                    ),
                    task: task.into(),
                    node: Some(id),
                    parent: Some(task.into()),
                },
            );
        }
        included += 1;
        if included == cap {
            break;
        }
    }
    if included == 0 {
        if query.is_some() {
            event(
                root,
                run,
                &format!("recall-{task}-empty"),
                EventData {
                    kind: "retrieval".into(),
                    role: crate::ROLES[role].into(),
                    title: "No memory selected".into(),
                    detail: if candidate_count == 0 {
                        format!("{scope_reason} · No eligible verified lesson matched task terms.")
                    } else {
                        format!("{scope_reason} · {candidate_count} candidates exceeded the token budget.")
                    },
                    task: task.into(),
                    node: None,
                    parent: Some(task.into()),
                },
            );
        }
        return Ok(String::new());
    }
    Ok(answer)
}

fn index_terms(conn: &Connection, id: &str, lesson: &Lesson, shared: bool) -> Result<()> {
    conn.execute(
        "DELETE FROM terms WHERE lesson=?1 AND shared=?2",
        params![id, shared],
    )
    .map_err(err)?;
    for term in terms(&format!("{} {}", lesson.problem, lesson.action)) {
        conn.execute(
            "INSERT INTO terms VALUES (?1,?2,?3)",
            params![term, id, shared],
        )
        .map_err(err)?;
    }
    Ok(())
}

pub(crate) fn review(
    root: &Path,
    project: &Path,
    id: &str,
    publication: Option<(String, String)>,
) -> Result<()> {
    let mut conn = db(root)?;
    let tx = conn.transaction().map_err(err)?;
    let project = project_key(project);
    let lesson = publication.map(|(problem, action)| Lesson {
        version: 1,
        problem: clean(&problem, 360),
        action: clean(&action, 560),
    });
    if let Some(lesson) = &lesson {
        if lesson.problem.is_empty()
            || lesson.action.is_empty()
            || lesson.text().contains("[hidden]")
            || lesson
                .text()
                .split_whitespace()
                .any(|part| part.starts_with('/') || part.starts_with("~/") || part.contains("://"))
        {
            return Err("Enter a generalized problem and approach without credentials.".into());
        }
    }
    let body = lesson
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(err)?;
    let changed = tx.execute(
        "UPDATE lessons SET shared=?1, updated=?2 WHERE id=?3 AND project=?4 AND state='verified' AND (?1 IS NULL OR scope IS NOT NULL)",
        params![body, timestamp() as u64, id, project]).map_err(err)?;
    if changed != 1 {
        return Err(
            "This lesson is unavailable or its run had no compatible sharing scope.".into(),
        );
    }
    if let Some(lesson) = &lesson {
        index_terms(&tx, id, lesson, true)?;
    } else {
        tx.execute("DELETE FROM terms WHERE lesson=?1 AND shared=1", [id])
            .map_err(err)?;
    }
    let (title, detail) = if lesson.is_some() {
        (
            "Lesson approved",
            "Generalized lesson available within its exact profile and versions.",
        )
    } else {
        (
            "Sharing revoked",
            "Lesson available only within its source project.",
        )
    };
    review_event(&tx, &project, id, title, detail)?;
    tx.commit().map_err(err)?;
    notify_dashboard();
    Ok(())
}

pub(crate) fn archive(root: &Path, project: &Path, id: &str, archived: bool) -> Result<()> {
    let mut conn = db(root)?;
    let tx = conn.transaction().map_err(err)?;
    let project = project_key(project);
    let (current, next, title, detail) = if archived {
        (
            "verified",
            "archived",
            "Lesson archived",
            "Removed from recall. Linked evidence is retained.",
        )
    } else {
        (
            "archived",
            "verified",
            "Lesson restored",
            "Available in its source project. Sharing requires approval.",
        )
    };
    let changed = tx.execute(
        "UPDATE lessons SET state=?1,shared=NULL,updated=?2 WHERE id=?3 AND project=?4 AND state=?5",
        params![next, timestamp() as u64, id, project, current],
    ).map_err(err)?;
    if changed != 1 {
        return Err("The lesson is unavailable or already has that status.".into());
    }
    tx.execute("DELETE FROM terms WHERE lesson=?1 AND shared=1", [id])
        .map_err(err)?;
    review_event(&tx, &project, id, title, detail)?;
    tx.commit().map_err(err)?;
    notify_dashboard();
    Ok(())
}

fn review_event(
    conn: &Connection,
    project: &str,
    id: &str,
    title: &str,
    detail: &str,
) -> Result<()> {
    let source: Option<(String, String)> = conn
        .query_row(
            "SELECT run, assignment FROM lesson_evidence WHERE lesson=?1 LIMIT 1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(err)?;
    let Some((source, assignment)) = source else {
        return Ok(());
    };
    let body = EventData {
        kind: "review".into(),
        role: "orchestrator".into(),
        title: title.into(),
        detail: detail.into(),
        task: String::new(),
        node: Some(id.into()),
        parent: Some(assignment),
    };
    conn.execute(
        "INSERT INTO events(run,event_key,at,body)
         SELECT id,?1,?2,?3 FROM runs WHERE id=?4 AND project=?5",
        params![
            uuid::Uuid::new_v4().to_string(),
            timestamp() as u64,
            serde_json::to_string(&body).map_err(err)?,
            source,
            project
        ],
    )
    .map_err(err)?;
    Ok(())
}

async fn fingerprint(run: &Run) -> Option<String> {
    let project = run.folder.clone();
    let inputs = run.graph.as_ref()?.settings.inputs.clone();
    tauri::async_runtime::spawn_blocking(move || fingerprint_sync(&project, &inputs))
        .await
        .ok()
        .flatten()
}

fn fingerprint_sync(project: &Path, inputs: &[PathBuf]) -> Option<String> {
    let git_program = ["git", "/opt/homebrew/bin/git", "/usr/local/bin/git"]
        .into_iter()
        .find(|program| {
            std::process::Command::new(program)
                .arg("--version")
                .output()
                .is_ok_and(|result| result.status.success())
        })?;
    let git = |args: &[&str]| {
        let result = std::process::Command::new(git_program)
            .args(["-C"])
            .arg(project)
            .args(args)
            .output()
            .ok()?;
        result.status.success().then_some(result.stdout)
    };
    let top = git(&["rev-parse", "--show-toplevel"])?;
    if fs::canonicalize(Path::new(std::str::from_utf8(&top).ok()?.trim()))
        .ok()?
        .as_path()
        != project
    {
        return None;
    }
    let revision = git(&["rev-parse", "HEAD"])?;
    let files = git(&[
        "ls-files",
        "--cached",
        "--others",
        "--exclude-standard",
        "-z",
    ])?;
    let paths: BTreeSet<&[u8]> = files
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .chain(inputs.iter().map(|input| input.as_os_str().as_bytes()))
        .collect();
    if inputs.iter().any(|input| !project.join(input).is_file()) {
        return None;
    }
    let mut digest = Sha256::new();
    digest.update(revision);
    let mut total = 0u64;
    for relative in paths {
        let path = project.join(std::ffi::OsStr::from_bytes(relative));
        digest.update((relative.len() as u64).to_le_bytes());
        digest.update(relative);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() => {
                if !path.canonicalize().ok()?.starts_with(project) {
                    return None;
                }
                total = total.checked_add(metadata.len())?;
                if total > 512 * 1024 * 1024 {
                    return None;
                }
                digest.update(metadata.len().to_le_bytes());
                let mut file = fs::File::open(path).ok()?;
                io::copy(&mut file, &mut digest).ok()?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => digest.update(b"deleted"),
            _ => return None,
        }
    }
    Some(format!("{:x}", digest.finalize()))
}

#[derive(Serialize, Deserialize)]
struct Evidence {
    check_id: String,
    program: PathBuf,
    args: Vec<String>,
    exit_code: Option<i32>,
    elapsed_ms: u64,
    result: String,
    output: String,
}

async fn drain(mut pipe: impl AsyncReadExt + Unpin) -> io::Result<Vec<u8>> {
    let mut retained = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let count = pipe.read(&mut chunk).await?;
        if count == 0 {
            return Ok(retained);
        }
        let available = 4096usize.saturating_sub(retained.len());
        retained.extend_from_slice(&chunk[..count.min(available)]);
    }
}

async fn execute_check(project: &Path, check: &Check) -> Evidence {
    let start = std::time::Instant::now();
    let result = async {
        let mut child = Command::new(&check.program)
            .args(&check.args)
            .current_dir(project)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let stdout = child.stdout.take().expect("configured stdout pipe");
        let stderr = child.stderr.take().expect("configured stderr pipe");
        tokio::try_join!(child.wait(), drain(stdout), drain(stderr))
    };
    let (exit_code, result, output) =
        match tokio::time::timeout(Duration::from_secs(60), result).await {
            Ok(Ok((status, stdout, stderr))) => {
                let output = clean(
                    &format!(
                        "{}\n{}",
                        String::from_utf8_lossy(&stdout),
                        String::from_utf8_lossy(&stderr)
                    ),
                    640,
                );
                (
                    status.code(),
                    if status.success() { "passed" } else { "failed" },
                    output,
                )
            }
            Ok(Err(_)) => (None, "could not run", String::new()),
            Err(_) => (None, "timed out", String::new()),
        };
    Evidence {
        check_id: check.id.clone(),
        program: check.program.clone(),
        args: check.args.iter().map(|arg| clean(arg, 200)).collect(),
        exit_code,
        elapsed_ms: start.elapsed().as_millis() as u64,
        result: result.into(),
        output,
    }
}

#[derive(Deserialize)]
pub(crate) struct CheckRequest {
    assignment: String,
    check_id: String,
}

async fn record_check(
    root: &Path,
    run: &Run,
    assignment: &str,
    task: &str,
    id: &str,
    check: &Check,
    fingerprint_before: &str,
) -> Result<(bool, String)> {
    event(
        root,
        run,
        &format!("check-started-{id}"),
        EventData {
            kind: "check_started".into(),
            role: "tester".into(),
            title: format!("Running {}", check.id),
            detail: "SPIRAL is executing an approved project check.".into(),
            task: task.into(),
            node: None,
            parent: Some(assignment.into()),
        },
    );
    let evidence = execute_check(&run.folder, check).await;
    let unchanged = fingerprint(run).await.as_deref() == Some(fingerprint_before);
    let success = evidence.exit_code == Some(0) && unchanged;
    let detail = format!(
        "{} · {} ms{}{}{}",
        evidence.result,
        evidence.elapsed_ms,
        evidence
            .exit_code
            .map(|code| format!(" · Exit {code}"))
            .unwrap_or_default(),
        if unchanged {
            String::new()
        } else {
            " · Source changed".into()
        },
        if evidence.output.is_empty() {
            String::new()
        } else {
            format!("\n{}", evidence.output)
        }
    );
    let execution = format!(
        "\n{} {}\nSource {}",
        evidence.program.display(),
        evidence.args.join(" "),
        &fingerprint_before[..12.min(fingerprint_before.len())]
    );
    let detail = format!("{detail}{execution}");
    let conn = db(root)?;
    conn.execute(
        "INSERT INTO evidence VALUES(?1,?2,?3,?4,?5,?6)",
        params![
            run.id,
            assignment,
            id,
            success,
            fingerprint_before,
            serde_json::to_string(&evidence).map_err(err)?
        ],
    )
    .map_err(err)?;
    event(
        root,
        run,
        &format!("check-{id}"),
        EventData {
            kind: if success {
                "check_passed"
            } else {
                "check_failed"
            }
            .into(),
            role: "tester".into(),
            title: format!(
                "{} {}",
                check.id,
                if success { "passed" } else { "did not verify" }
            ),
            detail: detail.clone(),
            task: task.into(),
            node: Some(id.into()),
            parent: Some(assignment.into()),
        },
    );
    Ok((success, detail))
}

pub(crate) async fn requested_check(
    root: &Path,
    run: &Run,
    request: CheckRequest,
    id: &str,
) -> Result<String> {
    let config = &run.graph.as_ref().ok_or("Graph mode disabled.")?.settings;
    let queue = root.join(&run.id).join("mail");
    let current: String =
        serde_json::from_slice(&fs::read(queue.join("verification-assignment.json")).map_err(err)?)
            .map_err(err)?;
    if !valid_id(id) || !valid_id(&request.assignment) || current != request.assignment {
        return Err("This tester assignment has been superseded.".into());
    }
    let task = task_before(&queue, Some(&current)).ok_or("No recorded task for the check.")?;
    if latest_task(&queue).as_deref() != Some(&task) {
        return Err("The check request belongs to an earlier task.".into());
    }
    let check = config
        .checks
        .iter()
        .find(|check| check.id == request.check_id)
        .ok_or("This check ID was not approved for the run.")?;
    let source = fingerprint(run)
        .await
        .ok_or("Could not fingerprint this Git worktree.")?;
    let (passed, detail) = record_check(root, run, &current, &task, id, check, &source).await?;
    if passed {
        Ok(detail)
    } else {
        Err(detail)
    }
}

pub(crate) async fn verify(
    root: &Path,
    run: &Run,
    assignment: &str,
    report: &str,
    task: &str,
) -> Result<()> {
    let config = &run.graph.as_ref().ok_or("Graph mode disabled")?.settings;
    if !valid_id(assignment) || !valid_id(report) {
        return Err("Invalid assignment or report ID.".into());
    }
    let directory = root.join(&run.id).join("mail");
    let current = || {
        let active = fs::read(root.join("active.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Run>(&bytes).ok())
            .is_some_and(|active| active.id == run.id);
        active
            && latest_task(&directory).as_deref() == Some(task)
            && fs::read(directory.join("verification-assignment.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<String>(&bytes).ok())
                .as_deref()
                == Some(assignment)
    };
    if !current() || config.checks.is_empty() {
        return Err(
            "Verification needs a current assignment and at least one approved check.".into(),
        );
    }
    let first = fingerprint(run)
        .await
        .ok_or("Could not fingerprint this Git worktree.")?;
    let mut passed = true;
    let mut checks = Vec::new();
    for check in &config.checks {
        if !current() || fingerprint(run).await.as_deref() != Some(&first) {
            return Err("The assignment or source tree changed during verification.".into());
        }
        let existing =
            {
                let conn = db(root)?;
                conn.query_row(
                "SELECT id,passed FROM evidence WHERE run=?1 AND assignment=?2 AND fingerprint=?3
                 AND json_extract(body,'$.check_id')=?4 ORDER BY rowid DESC LIMIT 1",
                params![run.id, assignment, first, check.id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?)),
            ).optional().map_err(err)?
            };
        let (check_id, success) = if let Some((id, true)) = existing {
            (id, true)
        } else {
            let id = format!("{report}-{}-{}", uuid::Uuid::new_v4(), check.id);
            let (success, _) =
                record_check(root, run, assignment, task, &id, check, &first).await?;
            (id, success)
        };
        checks.push(check_id);
        passed &= success;
    }
    if !passed || !current() || fingerprint(run).await.as_deref() != Some(&first) {
        return Err("One or more required checks did not verify this source tree.".into());
    }
    let mail = |id: &str| -> Option<Mail> {
        if !valid_id(id) {
            return None;
        }
        serde_json::from_slice(&fs::read(directory.join(format!("{id}.sent"))).ok()?).ok()
    };
    let approach = mail(assignment).ok_or("The checked builder assignment is missing.")?;
    let brief = mail(task).ok_or("The checked task is missing.")?;
    if approach.sender != "builder" || approach.recipient != "tester" || brief.sender != "user" {
        return Err("The check could not be linked to recorded handoffs.".into());
    }
    let lesson = Lesson {
        version: 1,
        problem: clean(&brief.message, 360),
        action: clean(&approach.message, 560),
    };
    let scope = scope(run);
    let project = project_key(&run.folder);
    let profile = profile_key(run);
    let mut conn = db(root)?;
    let id = learning::identity(&conn, &project, &profile, &scope, &lesson)?;
    let tx = conn.transaction().map_err(err)?;
    tx.execute(
        "INSERT INTO lessons(id,project,profile,scope,body,state,updated) VALUES(?1,?2,?3,?4,?5,'verified',?6)
         ON CONFLICT(id) DO UPDATE SET updated=excluded.updated,body=excluded.body",
        params![id, project, profile, scope, serde_json::to_string(&lesson).map_err(err)?, timestamp() as u64],
    ).map_err(err)?;
    learning::record(&tx, run, task, assignment, &id, "verified", report)?;
    let history = learning::history(&tx, &id)?;
    let state: String = tx
        .query_row("SELECT state FROM lessons WHERE id=?1", [&id], |row| {
            row.get(0)
        })
        .map_err(err)?;
    index_terms(&tx, &id, &lesson, false)?;
    for check in &checks {
        tx.execute(
            "INSERT OR IGNORE INTO lesson_evidence VALUES(?1,?2,?3,?4)",
            params![id, run.id, assignment, check],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    let last_check = checks.pop();
    event(
        root,
        run,
        &format!("lesson-{report}"),
        EventData {
            kind: "lesson".into(),
            role: "tester".into(),
            title: if state != "verified" {
                format!("Checked again · still {state}")
            } else if history.0 > 1 {
                "Lesson verified again".into()
            } else {
                "Verified lesson candidate".into()
            },
            detail: format!(
                "Verified on {} independent task(s) · {} failed task(s) in 90 days\n{}\n{}",
                history.0,
                history.1,
                if state != "verified" {
                    "Excluded from recall"
                } else if scope.is_some() {
                    "Private · Available for review and approval"
                } else {
                    "Private · Profile or required dependency versions are unknown"
                },
                lesson.text()
            ),
            task: task.into(),
            node: Some(id),
            parent: last_check,
        },
    );
    Ok(())
}

pub(crate) fn rate(root: &Path, run: &Run, report: &str, accepted: bool) -> Result<()> {
    let mut conn = db(root)?;
    let tx = conn.transaction().map_err(err)?;
    let id: Option<String> = tx
        .query_row(
            "SELECT json_extract(body,'$.node') FROM events WHERE run=?1 AND event_key=?2",
            params![run.id, format!("lesson-{report}")],
            |row| row.get(0),
        )
        .optional()
        .map_err(err)?;
    let Some(id) = id else { return Ok(()) };
    tx.execute(
        "INSERT INTO assessments VALUES(?1,?2,?3,?4) ON CONFLICT(run,report) DO UPDATE SET accepted=excluded.accepted",
        params![run.id, report, id, accepted],
    ).map_err(err)?;
    if accepted {
        tx.execute(
            "UPDATE lessons SET state='verified' WHERE id=?1 AND state<>'archived'",
            [&id],
        )
        .map_err(err)?;
    } else {
        tx.execute(
            "UPDATE lessons SET state=CASE WHEN state='archived' THEN 'archived' ELSE 'rejected' END,shared=NULL WHERE id=?1",
            [&id],
        )
        .map_err(err)?;
        tx.execute("DELETE FROM terms WHERE lesson=?1 AND shared=1", [&id])
            .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    event(
        root,
        run,
        &format!("feedback-{report}-{}", uuid::Uuid::new_v4()),
        EventData {
            kind: "review".into(),
            role: "orchestrator".into(),
            title: if accepted {
                "Outcome confirmed"
            } else {
                "Outcome rejected"
            }
            .into(),
            detail: if accepted {
                "User confirmed the outcome."
            } else {
                "Lesson removed from recall and sharing."
            }
            .into(),
            task: String::new(),
            node: Some(id),
            parent: None,
        },
    );
    Ok(())
}

pub(crate) fn latest_task(directory: &Path) -> Option<String> {
    task_before(directory, None)
}

pub(crate) fn task_before(directory: &Path, assignment: Option<&str>) -> Option<String> {
    let mut files = fs::read_dir(directory)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "sent"))
        .collect::<Vec<_>>();
    files.sort_unstable();
    files.into_iter().rev().find_map(|path| {
        let id = path.file_stem()?.to_str()?;
        if assignment.is_some_and(|assignment| id >= assignment) {
            return None;
        }
        let mail: Mail = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
        (mail.sender == "user").then(|| id.to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_round_trip_preserves_delimiters_and_unicode() {
        let lesson = Lesson {
            version: 1,
            problem: "Vulkan | layout".into(),
            action: "Compile λ".into(),
        };
        let decoded = Lesson::parse_glyph(&lesson.glyph().unwrap()).unwrap();
        assert_eq!(decoded.text(), lesson.text());
        assert!(lesson.glyph().unwrap().is_ascii());
        assert!(Lesson::parse_glyph("G2|[]").is_err());
    }

    fn insert_lesson(
        conn: &Connection,
        id: &str,
        project: &str,
        profile: &str,
        scope: &str,
    ) -> Result<()> {
        let lesson = Lesson {
            version: 1,
            problem: "binding mismatch during resize".into(),
            action: "rebuild layout".into(),
        };
        conn.execute(
            "INSERT INTO lessons(id,project,profile,scope,body,state) VALUES (?1,?2,?3,?4,?5,'verified')",
            params![id, project, profile, scope, serde_json::to_string(&lesson).map_err(err)?],
        ).map_err(err)?;
        index_terms(conn, id, &lesson, false)
    }

    #[test]
    fn eligible_scope_filters_private_and_published_lessons_before_ranking() -> Result<()> {
        let root = tempfile::tempdir().map_err(err)?;
        let conn = db(root.path())?;
        let web = project_key(Path::new("/web"));
        let peer = project_key(Path::new("/peer"));
        insert_lesson(&conn, "private", &web, "web", "web|vue=3.5.0")?;
        insert_lesson(&conn, "published", &web, "web", "web|vue=3.5.0")?;
        insert_lesson(&conn, "private-vulkan", &web, "vulkan", "vulkan|sdk=1.4.0")?;
        review(
            root.path(),
            Path::new("/web"),
            "published",
            Some(("binding mismatch".into(), "rebuild layout".into())),
        )?;
        let find = |project, profile, scope| rank(&conn, project, profile, scope, "binding resize");
        assert_eq!(find(&peer, "web", Some("web|vue=3.5.0"))?, ["published"]);
        assert!(find(&peer, "web", Some("web|vue=3.6.0"))?.is_empty());
        assert!(find(&peer, "vulkan", Some("vulkan|sdk=1.4.0"))?.is_empty());
        assert!(find(&peer, "web", None)?.is_empty());
        assert!(!find(&web, "web", Some("web|vue=3.5.0"))?.contains(&"private-vulkan".to_owned()));
        assert_eq!(
            find(&web, "vulkan", Some("vulkan|sdk=1.4.0"))?,
            ["private-vulkan"]
        );
        review(root.path(), Path::new("/web"), "published", None)?;
        assert!(find(&peer, "web", Some("web|vue=3.5.0"))?.is_empty());
        archive(root.path(), Path::new("/web"), "private", true)?;
        assert!(!find(&web, "web", Some("web|vue=3.5.0"))?.contains(&"private".to_owned()));
        archive(root.path(), Path::new("/web"), "private", false)?;
        assert!(find(&web, "web", Some("web|vue=3.5.0"))?.contains(&"private".to_owned()));
        Ok(())
    }

    #[test]
    fn recall_enforces_the_full_budget_and_never_sends_to_cloud_roles() -> Result<()> {
        use crate::{ModelChoice, Provider};
        use tokenizers::{models::wordlevel::WordLevel, pre_tokenizers::whitespace::Whitespace};
        let root = tempfile::tempdir().map_err(err)?;
        let path = root.path().join("tokenizer.json");
        let model = WordLevel::builder()
            .vocab([("[UNK]".to_owned(), 0)].into_iter().collect())
            .unk_token("[UNK]".into())
            .build()
            .map_err(err)?;
        let mut tokenizer = tokenizers::Tokenizer::new(model);
        tokenizer.with_pre_tokenizer(Some(Whitespace));
        tokenizer.save(&path, false).map_err(err)?;
        let project = root.path().join("work");
        save_settings(
            root.path(),
            &project,
            Settings {
                enabled: true,
                tokenizer_model: "fixture".into(),
                tokenizer_path: path,
                checks: vec![Check {
                    id: "test".into(),
                    program: "/usr/bin/true".into(),
                    args: vec![],
                    launcher: false,
                }],
                ..Settings::default()
            },
        )?;
        let mut run: Run = serde_json::from_value(serde_json::json!({
            "id":"spiral-fixture", "folder":project, "panes":["1","2","3"]
        }))
        .map_err(err)?;
        run.graph = snapshot(root.path(), &project)?;
        let choice = |provider| ModelChoice {
            provider,
            model: "fixture".into(),
        };
        run.selections = Some([
            choice(Provider::Local),
            choice(Provider::Openai),
            choice(Provider::Local),
        ]);
        let conn = db(root.path())?;
        for (id, length) in [("one", 400), ("two", 400), ("three", 725)] {
            let lesson = Lesson {
                version: 1,
                problem: format!("shader layout {id}"),
                action: "compile ".repeat(length),
            };
            conn.execute(
                "INSERT INTO lessons(id,project,profile,body,state) VALUES (?1,?2,'',?3,'verified')",
                params![id, project_key(&project), serde_json::to_string(&lesson).map_err(err)?],
            ).map_err(err)?;
            index_terms(&conn, id, &lesson, false)?;
        }
        let text = retrieve(root.path(), &run, 0, "task", Some("shader layout"));
        assert_eq!(text.matches("Problem:").count(), 1);
        assert!(tokenizer.encode(text.as_str(), false).map_err(err)?.len() <= BUDGET);
        assert!(retrieve(root.path(), &run, 1, "task", None).is_empty());
        assert_eq!(retrieve(root.path(), &run, 2, "task", None), text);
        Ok(())
    }

    #[test]
    fn dashboard_cursor_and_replay_are_project_scoped() -> Result<()> {
        let root = tempfile::tempdir().map_err(err)?;
        let run: Run = serde_json::from_value(serde_json::json!({
            "id":"spiral-test", "folder":"/web", "panes":["1","2","3"]
        }))
        .map_err(err)?;
        let data = EventData {
            kind: "task".into(),
            role: "orchestrator".into(),
            title: "Task".into(),
            detail: "Project detail".into(),
            task: "test".into(),
            node: Some("test".into()),
            parent: None,
        };
        assert!(event(root.path(), &run, "one", data.clone()));
        assert!(!event(root.path(), &run, "one", data.clone()));
        assert!(event(root.path(), &run, "two", data));
        let snapshot = dashboard(root.path(), &run.folder, Some(run.id.clone()), None, 0)?;
        assert_eq!(snapshot.events.len(), 2);
        let cursor = snapshot.events[0].cursor;
        assert_eq!(
            dashboard(root.path(), &run.folder, Some(run.id.clone()), None, cursor)?
                .events
                .len(),
            1
        );
        let wrong = dashboard(root.path(), Path::new("/engine"), None, Some(run.id), 0)?;
        assert!(wrong.events.is_empty() && wrong.recent.is_empty());
        Ok(())
    }

    #[test]
    fn runtime_evidence_tracks_exit_and_dirty_source() -> Result<()> {
        tauri::async_runtime::block_on(async {
            let root = tempfile::tempdir().map_err(err)?;
            let project = tempfile::tempdir().map_err(err)?;
            let folder = project.path().canonicalize().map_err(err)?;
            let git = |args: &[&str]| -> Result<()> {
                let output = std::process::Command::new("git")
                    .current_dir(&folder)
                    .args(args)
                    .output()
                    .map_err(err)?;
                if output.status.success() {
                    Ok(())
                } else {
                    Err(String::from_utf8_lossy(&output.stderr).into())
                }
            };
            git(&["init", "-q"])?;
            fs::write(folder.join("source"), "original").map_err(err)?;
            git(&["add", "source"])?;
            git(&[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-qm",
                "baseline",
            ])?;
            let run: Run = serde_json::from_value(serde_json::json!({
                "id": "spiral-check", "folder":folder, "panes":["1","2","3"],
                "graph":{"settings":{"enabled":true}}
            }))
            .map_err(err)?;
            track_run(root.path(), &run)?;
            let before = fingerprint(&run)
                .await
                .ok_or("Fixture fingerprint failed")?;
            let check = |program: &str| Check {
                id: "fixture".into(),
                program: program.into(),
                args: vec![],
                launcher: false,
            };
            assert!(
                record_check(
                    root.path(),
                    &run,
                    "assignment",
                    "task",
                    "pass",
                    &check("/usr/bin/true"),
                    &before
                )
                .await?
                .0
            );
            assert!(
                !record_check(
                    root.path(),
                    &run,
                    "assignment",
                    "task",
                    "fail",
                    &check("/usr/bin/false"),
                    &before
                )
                .await?
                .0
            );
            fs::write(folder.join("source"), "edited").map_err(err)?;
            assert!(
                !record_check(
                    root.path(),
                    &run,
                    "assignment",
                    "task",
                    "stale",
                    &check("/usr/bin/true"),
                    &before
                )
                .await?
                .0
            );
            let conn = db(root.path())?;
            assert_eq!(
                conn.query_row("SELECT COUNT(*) FROM evidence WHERE passed=1", [], |row| {
                    row.get::<_, u32>(0)
                })
                .map_err(err)?,
                1
            );
            Ok(())
        })
    }

    #[test]
    #[ignore = "generates 1 million local synthetic records"]
    fn indexed_retrieval_benchmark() -> Result<()> {
        let directory = tempfile::tempdir().map_err(err)?;
        let mut conn = db(directory.path())?;
        for (start, end) in [(1, 100_000), (100_001, 1_000_000)] {
            let tx = conn.transaction().map_err(err)?;
            tx.execute(
                "WITH RECURSIVE series(n) AS (VALUES(?1) UNION ALL SELECT n+1 FROM series WHERE n<?2)
                 INSERT INTO lessons(id,project,profile,scope,body,state)
                 SELECT printf('fixture-%d',n),printf('project-%d',n%1500),printf('profile-%d',n%25),
                        printf('scope-%d',n%75),'{}','verified' FROM series",
                params![start, end],
            ).map_err(err)?;
            tx.execute(
                "WITH RECURSIVE series(n) AS (VALUES(?1) UNION ALL SELECT n+1 FROM series WHERE n<?2)
                 INSERT INTO terms SELECT CASE WHEN n%15=0 THEN 'resize' ELSE printf('term-%d', n%2000) END,
                        printf('fixture-%d',n),0 FROM series",
                params![start, end],
            ).map_err(err)?;
            tx.commit().map_err(err)?;
            let mut samples = Vec::new();
            for _ in 0..51 {
                let started = std::time::Instant::now();
                assert!(!rank(
                    &conn,
                    "project-0",
                    "profile-0",
                    Some("scope-0"),
                    "resize swapchain"
                )?
                .is_empty());
                samples.push(started.elapsed().as_secs_f64() * 1000.0);
            }
            samples.remove(0);
            samples.sort_by(f64::total_cmp);
            println!("{end} lessons: warm rank p95 {:.2} ms", samples[47]);
            if end == 100_000 {
                assert!(samples[47] <= 100.0);
            }
        }
        Ok(())
    }
}
