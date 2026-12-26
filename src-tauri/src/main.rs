mod attachments;
mod audio;
mod blender;
mod chatgpt;
mod code_workspace;
mod dictation;
mod glyphchain;
mod knowledge;
mod memory;
mod metrics;
mod profiles;
mod media;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;
use tokio::{process::Command, sync::Mutex, time};
use uuid::Uuid;

type Result<T> = std::result::Result<T, String>;
const ROLES: [&str; 3] = ["orchestrator", "builder", "tester"];

#[derive(Clone, Serialize, Deserialize)]
struct Run {
    id: String,
    folder: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selections: Option<[ModelChoice; 3]>,
    panes: [String; 3],
    #[serde(default)]
    blender_mcp: bool,
    #[serde(default)]
    image_inputs: Option<[bool; 3]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    profiles: Vec<profiles::Profile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    graph: Option<glyphchain::RunConfig>,
    #[serde(default)]
    learning_paused: bool,
}

#[derive(Deserialize)]
struct Request {
    endpoint: String,
    selections: [ModelChoice; 3],
    #[serde(default)]
    advisor: Option<ModelChoice>,
    #[serde(default)]
    guidance_off: bool,
    folder: String,
    brief: String,
    #[serde(default)]
    blender_mcp: bool,
    #[serde(default)]
    images: Vec<attachments::Upload>,
    #[serde(default)]
    profile_ids: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct ModelChoice {
    provider: Provider,
    model: String,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Provider {
    Local,
    Openai,
    Chatgpt,
}

struct OpenAi {
    key: String,
    models: Vec<String>,
    image_models: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Mail {
    sender: String,
    recipient: String,
    message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    verified_assignment: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    images: Vec<attachments::Image>,
}

struct App {
    root: PathBuf,
    gate: Mutex<()>,
    delivery_error: Mutex<Option<String>>,
    openai: Mutex<Option<OpenAi>>,
    verification_jobs: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    dictation: dictation::Dictation,
}

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn timestamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn private_dir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(err)
}

fn save(path: &Path, value: &impl Serialize) -> Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec(value).map_err(err)?).map_err(err)?;
    fs::rename(tmp, path).map_err(err)
}

impl App {
    fn active(&self) -> Result<Option<Run>> {
        match fs::read(self.root.join("active.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(err),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(err(error)),
        }
    }

    fn enqueue(root: &Path, run: &Run, mail: &Mail) -> Result<()> {
        if !ROLES.contains(&mail.recipient.as_str())
            || mail.message.trim().is_empty()
            || mail.message.len() > 48_000
        {
            return Err("Choose a role and enter a message of up to 12,000 characters.".into());
        }
        let id = format!("{}-{}", timestamp(), Uuid::new_v4());
        let directory = root.join(&run.id);
        if mail.sender == "user" {
            capture_project(&run.folder, &directory.join("checkpoints").join(&id))?;
        }
        save(&directory.join("mail").join(format!("{id}.json")), mail)
    }

    fn enqueue_user(
        root: &Path,
        run: &Run,
        recipient: String,
        message: String,
        uploads: Vec<attachments::Upload>,
    ) -> Result<()> {
        if !uploads.is_empty() {
            let index = ROLES
                .iter()
                .position(|role| *role == recipient)
                .ok_or("Choose an agent role.")?;
            let support = run
                .image_inputs
                .ok_or("Start a new run to attach images.")?;
            if !support[index] {
                return Err(format!("The selected {} model does not accept images. Choose a vision-capable model and start a new run.", ROLES[index]));
            }
        }
        let directory = root.join(&run.id);
        let images = attachments::store(&directory, uploads)?;
        let mail = Mail {
            sender: "user".into(),
            recipient,
            message,
            verified_assignment: None,
            images,
        };
        if let Err(error) = Self::enqueue(root, run, &mail) {
            attachments::remove(&directory, &mail.images);
            return Err(error);
        }
        let _ = fs::remove_file(directory.join("paused.json"));
        let state = directory.join("last-images.json");
        if let Err(error) = save(&state, &mail.images) {
            eprintln!(
                "Could not update attachment history for {}: {error}",
                run.id
            );
        }
        Ok(())
    }

    fn dispatch_check(&self, run: &Run) {
        if run.graph.is_none() {
            return;
        }
        let directory = self.root.join(&run.id).join("checks");
        let Ok(files) = fs::read_dir(directory) else {
            return;
        };
        let Ok(mut jobs) = self.verification_jobs.lock() else {
            return;
        };
        if jobs.iter().any(|job| job.starts_with(&run.id)) {
            return;
        }
        for entry in files.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("request") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|id| id.to_str()) else {
                continue;
            };
            if Uuid::parse_str(id).is_err() {
                continue;
            }
            let receipt = path.with_extension("response");
            if receipt.exists() {
                continue;
            }
            let key = format!("{}-{id}", run.id);
            jobs.insert(key.clone());
            let root = self.root.clone();
            let run = run.clone();
            let jobs = self.verification_jobs.clone();
            let id = id.to_owned();
            tauri::async_runtime::spawn(async move {
                let input = fs::read(path).map_err(err).and_then(|bytes| {
                    serde_json::from_slice::<glyphchain::CheckRequest>(&bytes).map_err(err)
                });
                let result = match input {
                    Ok(input) => glyphchain::requested_check(&root, &run, input, &id).await,
                    Err(error) => Err(error),
                };
                if let Err(error) = save(&receipt, &result) {
                    eprintln!("Could not persist runtime check: {error}");
                }
                if let Ok(mut jobs) = jobs.lock() {
                    jobs.remove(&key);
                }
            });
            break;
        }
    }

    async fn dispatch(&self, run: &Run) -> Result<bool> {
        self.dispatch_check(run);
        let mut paths = Vec::new();
        let queue = self.root.join(&run.id).join("mail");
        for entry in fs::read_dir(&queue)
            .map_err(|error| format!("Could not open handoff queue for {}: {error}", run.id))?
        {
            let path = entry.map_err(err)?.path();
            if path.extension().and_then(|value| value.to_str()) == Some("json")
                && path.file_stem().and_then(|stem| stem.to_str())
                    != Some("verification-assignment")
            {
                paths.push(path);
            }
        }
        if paths.is_empty() {
            return Ok(false);
        }
        paths.sort_unstable();
        let live = herdr_json(&run.id, &["agent", "list"]).await?;
        let agents = live["agents"]
            .as_array()
            .ok_or("Invalid Herdr agent list")?;
        let mut sent = [false; 3];

        for path in paths {
            let data = match fs::read(&path) {
                Ok(data) => data,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(format!(
                        "Could not read queued handoff {}: {error}",
                        path.display()
                    ))
                }
            };
            let mut mail: Mail = serde_json::from_slice(&data).map_err(err)?;
            let mut raw: Value = serde_json::from_slice(&data).map_err(err)?;
            if run.graph.is_some() {
                if let Some(assignment) = mail
                    .verified_assignment
                    .clone()
                    .filter(|_| mail.sender == "tester" && mail.recipient == "orchestrator")
                {
                    let report = path
                        .file_stem()
                        .and_then(|name| name.to_str())
                        .ok_or("Invalid verification report")?;
                    let allowed = |id: &str| {
                        Uuid::parse_str(id.split_once('-').map(|(_, suffix)| suffix).unwrap_or(""))
                            .is_ok()
                            && id
                                .split_once('-')
                                .is_some_and(|(prefix, _)| prefix.parse::<u128>().is_ok())
                    };
                    if !allowed(report) || !allowed(&assignment) {
                        return Err("Invalid verification assignment or report.".into());
                    }
                    let receipt = self
                        .root
                        .join(&run.id)
                        .join(format!("checked-{report}.json"));
                    let verdict: Option<Result<()>> = fs::read(&receipt)
                        .ok()
                        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
                    match verdict {
                        Some(Ok(())) => {}
                        Some(Err(reason)) => {
                            let runtime_blocked =
                                reason.starts_with("Browser verification blocked.");
                            if !runtime_blocked {
                                mail.recipient = "builder".into();
                            }
                            mail.verified_assignment = None;
                            mail.message = format!(
                                "SPIRAL verification needs attention: {reason}\nTester report: {}",
                                mail.message
                            );
                            raw = serde_json::to_value(&mail).map_err(err)?;
                            raw["repair_assignment"] = json!(assignment);
                            save(&path, &raw)?;
                            record_graph_event(
                                &self.root,
                                run,
                                &format!("verification-{report}"),
                                glyphchain::EventData {
                                    kind: "check_failed".into(),
                                    role: "tester".into(),
                                    title: "Verification needs attention".into(),
                                    detail: reason,
                                    task: glyphchain::latest_task(&queue).unwrap_or_default(),
                                    node: None,
                                    parent: Some(assignment),
                                },
                            );
                        }
                        None => {
                            let Some(task) = glyphchain::task_before(&queue, Some(&assignment))
                            else {
                                continue;
                            };
                            let key = format!("{}-{report}", run.id);
                            let jobs = self.verification_jobs.clone();
                            if jobs.lock().map_err(err)?.insert(key.clone()) {
                                let root = self.root.clone();
                                let run = run.clone();
                                let report = report.to_owned();
                                tauri::async_runtime::spawn(async move {
                                    let result = glyphchain::verify(
                                        &root,
                                        &run,
                                        &assignment,
                                        &report,
                                        &task,
                                    )
                                    .await;
                                    if let Err(error) = save(&receipt, &result) {
                                        eprintln!(
                                            "Could not persist runtime verification: {error}"
                                        );
                                    }
                                    if let Ok(mut jobs) = jobs.lock() {
                                        jobs.remove(&key);
                                    }
                                });
                            }
                            continue;
                        }
                    }
                }
            }
            if run.graph.is_some()
                && mail.sender == "tester"
                && mail.recipient == "orchestrator"
                && mail.verified_assignment.is_none()
                && !glyphchain::learning::handle_blocker(self, run, &queue, &mut mail).await?
            {
                continue;
            }
            if run.graph.is_some() && mail.sender == "orchestrator" && mail.recipient == "builder" {
                if let Some(task) = glyphchain::latest_task(&queue) {
                    if glyphchain::learning::verified(&self.root, run, &task)? {
                        fs::rename(&path, path.with_extension("blocked")).map_err(err)?;
                        record_graph_event(
                            &self.root,
                            run,
                            &format!("preserve-{task}"),
                            glyphchain::EventData {
                                kind: "preserved".into(),
                                role: "orchestrator".into(),
                                title: "Passing result preserved".into(),
                                detail:
                                    "The checks passed. Send a follow-up to request another change."
                                        .into(),
                                task: task.clone(),
                                node: None,
                                parent: Some(task),
                            },
                        );
                        continue;
                    }
                }
            }
            if run.graph.is_some()
                && mail.sender == "tester"
                && mail.recipient == "builder"
                && !glyphchain::learning::refine(self, run, &path, &mut mail, &raw).await?
            {
                continue;
            }
            let Some(index) = ROLES.iter().position(|role| *role == mail.recipient) else {
                continue;
            };
            if sent[index] {
                continue;
            }
            let agent = agents
                .iter()
                .find(|agent| agent["pane_id"] == run.panes[index]);
            if agent.is_some_and(|agent| !ready_for_prompt(agent)) {
                continue;
            }
            if agent.is_none() {
                if !start_role_if_available(&self.root, run, index).await? {
                    continue;
                }
                // Pi's integration can report readiness after Herdr detects the process.
                let fresh = herdr_json(&run.id, &["agent", "list"]).await?;
                if !fresh["agents"].as_array().is_some_and(|agents| {
                    agents.iter().any(|agent| {
                        agent["pane_id"] == run.panes[index] && ready_for_prompt(agent)
                    })
                }) {
                    continue;
                }
            }

            if mail.sender == "tester" && mail.recipient == "orchestrator" {
                let id = path.file_stem().ok_or("Invalid tester report filename")?;
                let checkpoint = self.root.join(&run.id).join("checkpoints").join(id);
                if !checkpoint.exists() {
                    capture_project(&run.folder, &checkpoint)?;
                }
            }
            sent[index] = submit(&self.root, run, index, &path, &mail).await?;
            if index == 0
                && mail.sender == "user"
                && sent[index]
                && !agents.iter().any(|agent| agent["pane_id"] == run.panes[1])
            {
                // Herdr serializes launches. Warm the builder while the orchestrator
                // processes the brief, then refresh role state before more delivery.
                if let Err(error) = start_role_if_available(&self.root, run, 1).await {
                    eprintln!("Builder warm-up failed: {error}");
                }
                return Ok(true);
            }
        }
        Ok(sent.into_iter().any(|delivered| delivered))
    }
}

fn verified_completion(queue: &Path) -> Result<Option<String>> {
    let mut messages = fs::read_dir(queue)
        .map_err(err)?
        .collect::<io::Result<Vec<_>>>()
        .map_err(err)?;
    messages.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.file_name()));
    let mut report = None;
    for entry in messages {
        let path = entry.path();
        let Some(status @ ("json" | "submitting" | "sent" | "failed")) =
            path.extension().and_then(|ext| ext.to_str())
        else {
            continue;
        };
        let id = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        // The assignment marker is not a mail record.
        if id == "verification-assignment" {
            continue;
        }
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(err(error)),
        };
        let mail: Mail = serde_json::from_slice(&bytes).map_err(err)?;
        match (mail.sender.as_str(), mail.recipient.as_str()) {
            ("tester", "orchestrator") if report.is_none() => {
                let Some(assignment) = mail.verified_assignment.filter(|_| status == "sent") else {
                    return Ok(None);
                };
                report = Some((id.to_owned(), assignment));
            }
            ("builder", "tester") => {
                return Ok(report
                    .filter(|(_, assignment)| status == "sent" && assignment == id)
                    .map(|(id, _)| id));
            }
            ("user", _)
            | ("orchestrator", "builder")
            | ("tester", "builder")
            | ("builder", "orchestrator") => return Ok(None),
            _ => {}
        }
    }
    Ok(None)
}

fn ready_for_prompt(agent: &Value) -> bool {
    agent["interactive_ready"].as_bool() != Some(false)
        && matches!(
            agent["state"].as_str().or(agent["agent_status"].as_str()),
            Some("idle" | "done")
        )
}

fn herdr_error_code(error: &str) -> Option<String> {
    // Herdr puts its JSON response on stdout even when the CLI exits with an error.
    error.lines().find_map(|line| {
        let start = line.find('{')?;
        let response: Value = serde_json::from_str(&line[start..]).ok()?;
        response["error"]["code"].as_str().map(str::to_owned)
    })
}

fn prompt_rejected_before_delivery(error: &str) -> bool {
    matches!(
        herdr_error_code(error).as_deref(),
        Some("agent_not_found" | "agent_not_ready" | "agent_blocked")
    )
}

async fn submit(root: &Path, run: &Run, index: usize, path: &Path, mail: &Mail) -> Result<bool> {
    let id = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or("Invalid message ID")?;
    let mut prompt = format!("[SPIRAL {id} from {}]\n{}", mail.sender, mail.message);
    let task = if mail.sender == "user" {
        Some(id.to_owned())
    } else {
        path.parent().and_then(glyphchain::latest_task)
    };
    if let Some(task) = task.as_deref() {
        if mail.sender == "user" {
            record_graph_event(
                root,
                run,
                &format!("task-{id}"),
                glyphchain::EventData {
                    kind: "task".into(),
                    role: mail.recipient.clone(),
                    title: "Task submitted".into(),
                    detail: memory::clean(&mail.message, 300),
                    task: task.into(),
                    node: Some(task.into()),
                    parent: None,
                },
            );
        }
        let lessons = if run.graph.is_some() {
            let root = root.to_owned();
            let run = run.clone();
            let task = task.to_owned();
            let query = (mail.sender == "user").then(|| mail.message.clone());
            tauri::async_runtime::spawn_blocking(move || {
                glyphchain::retrieve(&root, &run, index, &task, query.as_deref())
            })
            .await
            .unwrap_or_default()
        } else if !run.learning_paused && mail.sender == "user" {
            let lessons = knowledge::recall(root, &run.folder, &mail.message);
            if lessons.is_empty() {
                lessons
            } else {
                format!("\n\nHistorical project outcomes (evidence to evaluate against the current task):\n{lessons}")
            }
        } else {
            String::new()
        };
        prompt.push_str(&lessons);
        if run.graph.as_ref().is_some_and(|g| g.automatic())
            && matches!(mail.recipient.as_str(), "builder" | "tester")
        {
            if let Some(note) = path
                .parent()
                .and_then(|queue| glyphchain::browser_instructions(queue, task))
            {
                prompt.push_str(&format!("\n\nRequired browser evidence. {note}"));
            }
        }
        if run.graph.is_some()
            && mail.sender == "tester"
            && mail.recipient == "orchestrator"
            && mail.verified_assignment.is_some()
        {
            prompt.push_str("\nSPIRAL confirmed verification on the current files.");
        }
    }
    // Resumed Herdr sessions may still have the previous workflow extension loaded.
    if let Some(site) = live_website(root, &run.folder) {
        prompt.push_str(&format!(
            "\n\nSPIRAL website preview ({site}). Keep the user's development server running. Edit the served sources in place for hot reload. Verify the launcher and requested changes on this same site. Do not rerun start.sh, stop the process or free its port."
        ));
    }
    let submitting = path.with_extension("submitting");
    match fs::rename(path, &submitting) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(format!(
                "Could not claim handoff to {}: {error}",
                mail.recipient
            ))
        }
    }
    // A direct user request must replace any previous verification marker.
    // Only the next Builder handoff can supply evidence for this new task.
    if mail.recipient == "tester"
        && (mail.sender == "builder" || (mail.sender == "user" && run.graph.is_some()))
    {
        if mail.sender == "user" {
            prompt.push_str("\n\nThis is a new user follow-up. For a change or fresh verification, delegate the request to Builder for a new handoff. Do not report verification against previous work.");
        }
        let marker = path.with_file_name("verification-assignment.json");
        if let Err(error) = save(&marker, &id) {
            fs::rename(&submitting, path).map_err(err)?;
            return Err(format!("Could not record the tester assignment: {error}"));
        }
    }
    let result = herdr(&run.id, &["agent", "prompt", &run.panes[index], &prompt]).await;
    let destination = match &result {
        Ok(_) => path.with_extension("sent"),
        Err(error) if prompt_rejected_before_delivery(error) => path.to_path_buf(),
        Err(_) => path.with_extension("failed"),
    };
    fs::rename(&submitting, &destination).map_err(|error| {
        format!(
            "Could not record handoff outcome for {}: {error}",
            mail.recipient
        )
    })?;
    match result {
        Ok(_) => {
            if mail.sender != "user" {
                let (kind, title) = match (mail.sender.as_str(), mail.recipient.as_str()) {
                    ("tester", "builder")
                        if run.graph.is_some() && mail.verified_assignment.is_none() =>
                    {
                        ("handoff", "Follow-up sent to Builder")
                    }
                    ("tester", "builder") => ("repair", "Repair requested"),
                    ("tester", "orchestrator") if mail.verified_assignment.is_none() => {
                        ("blocked", "Verification blocked")
                    }
                    ("tester", "orchestrator") => ("report", "Verification accepted"),
                    _ => ("handoff", "Assignment delivered"),
                };
                record_graph_event(
                    root,
                    run,
                    &format!("handoff-{id}"),
                    glyphchain::EventData {
                        kind: kind.into(),
                        role: mail.sender.clone(),
                        title: title.into(),
                        detail: format!(
                            "To {} · {}",
                            mail.recipient,
                            memory::clean(&mail.message, 240)
                        ),
                        task: task.clone().unwrap_or_default(),
                        node: Some(id.into()),
                        parent: mail
                            .verified_assignment
                            .clone()
                            .or_else(|| {
                                if kind == "blocked" {
                                    fs::read(path.with_file_name("verification-assignment.json"))
                                        .ok()
                                        .and_then(|b| serde_json::from_slice(&b).ok())
                                } else {
                                    None
                                }
                            })
                            .or(task),
                    },
                );
            }
            Ok(true)
        }
        Err(_) if destination == path => Ok(false),
        Err(error) => Err(format!(
            "Handoff to {} could not be confirmed: {error}",
            mail.recipient
        )),
    }
}

const MAIL_INTERVAL: Duration = Duration::from_millis(120);

async fn output(mut command: Command, deadline: Duration) -> Result<String> {
    let program = command
        .as_std()
        .get_program()
        .to_string_lossy()
        .into_owned();
    let result = time::timeout(
        deadline,
        command.kill_on_drop(true).stdin(Stdio::null()).output(),
    )
    .await
    .map_err(|_| format!("{program} timed out"))?
    .map_err(|error| format!("{program}: {error}"))?;
    if result.status.success() {
        Ok(String::from_utf8_lossy(&result.stdout).into_owned())
    } else {
        let error = String::from_utf8_lossy(&result.stderr);
        let stdout = String::from_utf8_lossy(&result.stdout);
        Err(format!("{program}: {} {}", error.trim(), stdout.trim()))
    }
}

#[tauri::command]
fn host_platform() -> &'static str {
    std::env::consts::OS
}

fn runtime_path() -> Option<std::ffi::OsString> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|home| home.join(".local/share")));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dedicated_bin = data.map(|data| data.join("spiral-runtime/node_modules/.bin"));
    let local_bin = home.map(|home| home.join(".local/bin"));
    let paths: Vec<_> = dedicated_bin
        .into_iter()
        .chain(std::env::split_paths(&path))
        .chain(local_bin)
        .collect();
    #[cfg(target_os = "macos")]
    let paths = add_package_bins(paths);
    std::env::join_paths(paths).ok()
}

#[cfg(target_os = "macos")]
fn add_package_bins(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    // Finder's PATH can select the Xcode Git shim before an installed Git.
    let mut index = paths
        .iter()
        .position(|p| p == Path::new("/usr/bin"))
        .unwrap_or(paths.len());
    for bin in ["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from) {
        if !paths.contains(&bin) {
            paths.insert(index, bin);
            index += 1;
        }
    }
    paths
}

fn runtime_command(program: &str) -> Command {
    let mut command = Command::new(program);
    if let Some(path) = runtime_path() {
        command.env("PATH", path);
    }
    command
}

fn herdr_command() -> Command {
    let mut command = runtime_command("herdr");
    for key in [
        "HERDR_ENV",
        "HERDR_SOCKET_PATH",
        "HERDR_PANE_ID",
        "HERDR_SESSION",
    ] {
        command.env_remove(key);
    }
    command
}

async fn herdr(id: &str, args: &[&str]) -> Result<String> {
    let mut command = herdr_command();
    command.args(["--session", id]).args(args);
    let deadline = if args.starts_with(&["agent", "start"]) {
        65
    } else {
        5
    };
    output(command, Duration::from_secs(deadline)).await
}

async fn herdr_json(id: &str, args: &[&str]) -> Result<Value> {
    let response: Value = serde_json::from_str(&herdr(id, args).await?).map_err(err)?;
    Ok(response.get("result").cloned().unwrap_or(response))
}

async fn start_role_if_available(root: &Path, run: &Run, index: usize) -> Result<bool> {
    let pane = &run.panes[index];
    let result = herdr_json(&run.id, &["pane", "process-info", "--pane", pane]).await?;
    let process = &result["process_info"];
    let shell = process["shell_pid"].as_u64();
    if shell.is_none() || process["foreground_process_group_id"].as_u64() != shell {
        return Ok(false);
    }

    match start_role(root, run, index).await {
        Ok(()) => Ok(true),
        // The shell can become busy between the process check and Herdr's launch.
        // Leave the handoff queued so discovery can pick up the existing agent.
        Err(error) if herdr_error_code(&error).as_deref() == Some("agent_pane_busy") => Ok(false),
        Err(error) => Err(format!("Could not start {}: {error}", ROLES[index])),
    }
}

async fn start_role(root: &Path, run: &Run, index: usize) -> Result<()> {
    let instruction = match index {
        0 => "Coordinate this software task. For a work request, your action is to call delegate once with recipient builder and a focused assignment including acceptance checks. Builder delegates verification to tester. Leave implementation and verification to those roles. Never declare success on a blocked report. Request the missing check or state what remains unverified.",
        1 => "Implement the assignment in this project. Preserve unrelated work. Run targeted checks. After edits and checks finish, call delegate by itself to hand tester a concise summary and exact check commands. Send real blockers to orchestrator.",
        _ => "Independently run the requested project checks. Do not edit files. After all checks pass, call report_verification by itself with the checks and results. If a check fails, use delegate to send the actionable failure to builder. If checks cannot run, use delegate to tell orchestrator what is blocked. A plain text reply does not deliver your report.",
    };
    let blender_instruction = if run.blender_mcp {
        match index {
            0 => "Live Blender mode is on. Assign the requested changes to the open Blender scene via the Blender MCP edit tool. Require the builder to hand off the object names and the tester to inspect those objects in the same live scene. A standalone Python script or a syntax check does not satisfy a live Blender request.",
            1 => "Live Blender mode is on. Inspect the live scene with blender_scene_info, then use blender_execute_code to make the requested changes in Blender itself. Preserve unrelated objects and existing work. For a new object, link it to the active scene, verify it is visible, and report its exact name to the tester. If requested to save a file, save to the requested path after applying the change. If MCP is unavailable, report a blocker instead of substituting a script.",
            _ => "Live Blender mode is on. Use blender_scene_info to independently inspect the live scene. Check the named objects and visible properties against the assignment. If objects are missing or hidden, tell the builder what to fix. Verify only after confirming the result in Blender.",
        }
    } else {
        ""
    };
    let instruction = format!("{instruction} {blender_instruction}");
    let model = if let Some(selections) = &run.selections {
        let choice = &selections[index];
        let provider = match choice.provider {
            Provider::Local => "spiral",
            Provider::Openai => "openai",
            Provider::Chatgpt => return Err("Browser sign-in is for guidance only.".into()),
        };
        format!("{provider}/{}", choice.model)
    } else {
        format!(
            "spiral/{}",
            run.model.as_deref().ok_or("No model saved for this run.")?
        )
    };
    let mut args = vec![
        "agent",
        "start",
        ROLES[index],
        "--kind",
        "pi",
        "--pane",
        &run.panes[index],
        "--timeout",
        "60000",
        "--",
        "--model",
        &model,
        "--thinking",
        "off",
        "--no-approve",
        "--no-mcp",
        "--no-skills",
        "--no-prompt-templates",
        "--append-system-prompt",
        &instruction,
    ];
    if index == 0 {
        args.extend(["--exclude-tools", "bash,edit,write"]);
    }
    if index == 2
        && run
            .profiles
            .iter()
            .any(|profile| profile.id == profiles::RUST_VULKAN)
    {
        args.extend(["--exclude-tools", "edit,write"]);
    }
    let prompt = profiles::prompt_path(&root.join(&run.id), ROLES[index]);
    if run
        .profiles
        .iter()
        .any(|profile| profile.id != profiles::GENERAL_PROGRAMMING)
    {
        if !prompt.is_file() {
            return Err(format!(
                "Run profile snapshot is missing: {}",
                prompt.display()
            ));
        }
        args.extend([
            "--append-system-prompt",
            prompt
                .to_str()
                .ok_or("Profile snapshot path must be valid UTF-8.")?,
        ]);
    }
    herdr(&run.id, &args).await?;
    Ok(())
}

fn field(value: &Value, key: &str) -> Result<String> {
    value[key]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("Herdr omitted {key}: {value}"))
}

#[tauri::command]
async fn models(endpoint: String) -> Result<Vec<LocalModel>> {
    Ok(local_catalog(&endpoint)
        .await?
        .iter()
        .filter_map(|model| {
            Some(LocalModel {
                id: model["id"].as_str()?.to_owned(),
                context_window: advertised_context_window(model),
            })
        })
        .collect())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalModel {
    id: String,
    context_window: Option<u64>,
}

async fn local_catalog(endpoint: &str) -> Result<Vec<Value>> {
    let mut url = reqwest::Url::parse(endpoint.trim()).map_err(err)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(
            "Enter an HTTP or HTTPS model endpoint without credentials or query parameters.".into(),
        );
    }
    url.set_path(&format!("{}/models", url.path().trim_end_matches('/')));
    fetch_models(url, None).await
}

async fn fetch_models(url: reqwest::Url, key: Option<&str>) -> Result<Vec<Value>> {
    let request = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(err)?
        .get(url);
    let request = match key {
        Some(key) => request.bearer_auth(key),
        None => request,
    };
    let response: Value = request
        .send()
        .await
        .map_err(err)?
        .error_for_status()
        .map_err(err)?
        .json()
        .await
        .map_err(err)?;
    let data = response["data"]
        .as_array()
        .ok_or("Expected an OpenAI-compatible model list.")?;
    Ok(data.clone())
}

#[tauri::command]
async fn connect_openai(app: tauri::State<'_, App>, api_key: String) -> Result<Vec<String>> {
    let key = if api_key.trim().is_empty() {
        std::env::var("OPENAI_API_KEY").map_err(|_| "Enter an OpenAI project API key.")?
    } else {
        api_key
    };
    let key = key.trim();
    if key.is_empty() || !key.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err("Enter a valid OpenAI project API key.".into());
    }

    let url = reqwest::Url::parse("https://api.openai.com/v1/models").map_err(err)?;
    let available = fetch_models(url, Some(key)).await?;
    let mut pi = runtime_command("pi");
    pi.args(["--no-extensions", "--no-mcp", "--list-models", "openai"])
        .env("OPENAI_API_KEY", key)
        .current_dir(&app.root);
    let supported = output(pi, Duration::from_secs(10)).await?;
    let mut images = Vec::new();
    let mut models = Vec::new();
    for line in supported.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        if let ["openai", model, _, _, _, image_support] = fields.as_slice() {
            if available.iter().any(|entry| entry["id"] == *model) {
                models.push((*model).to_owned());
                if *image_support == "yes" {
                    images.push((*model).to_owned());
                }
            }
        }
    }
    models.sort_unstable();
    models.dedup();
    if models.is_empty() {
        return Err(
            "Your OpenAI project and this Pi installation have no models in common.".into(),
        );
    }
    *app.openai.lock().await = Some(OpenAi {
        key: key.to_owned(),
        models: models.clone(),
        image_models: images,
    });
    Ok(models)
}

#[tauri::command]
async fn openai_models(app: tauri::State<'_, App>) -> Result<Vec<String>> {
    Ok(app
        .openai
        .lock()
        .await
        .as_ref()
        .map(|profile| profile.models.clone())
        .unwrap_or_default())
}

fn local_model_accepts_images(model: &Value) -> bool {
    [
        "/architecture/input_modalities",
        "/input_modalities",
        "/modalities/input",
        "/input",
    ]
    .iter()
    .filter_map(|path| model.pointer(path).and_then(Value::as_array))
    .flatten()
    .any(|item| item == "image")
}

fn advertised_context_window(model: &Value) -> Option<u64> {
    [
        "/context_length",
        "/max_model_len",
        "/max_context_length",
        "/limit/context",
        "/meta/n_ctx",
    ]
    .iter()
    .filter_map(|path| model.pointer(path).and_then(Value::as_u64))
    .filter(|tokens| *tokens > 0)
    .min()
}

fn local_model_config(id: &str, model: &Value) -> (Value, Value) {
    let context = advertised_context_window(model).unwrap_or(32_768);
    let output = model
        .pointer("/limit/output")
        .and_then(Value::as_u64)
        .filter(|tokens| *tokens > 0)
        .unwrap_or(context)
        .min(context / 3)
        .clamp(1, 16_384);
    let input = if local_model_accepts_images(model) {
        vec!["text", "image"]
    } else {
        vec!["text"]
    };
    let config = json!({"id": id, "name": id, "contextWindow": context, "maxTokens": output, "input": input});
    let compaction = json!({
        "reserveTokens": (output + context / 6).min(context.saturating_sub(1)),
        "keepRecentTokens": (context / 6).min(6_000)
    });
    (config, compaction)
}

async fn setup(
    root: &Path,
    run: &mut Run,
    endpoint: &str,
    openai_key: Option<&str>,
    brief: &str,
    needs_images: bool,
) -> Result<()> {
    let directory = root.join(&run.id);
    let pi = directory.join("pi");
    private_dir(&pi.join("extensions"))?;
    private_dir(&directory.join("mail"))?;
    if run.learning_paused {
        fs::write(directory.join("learning-paused"), []).map_err(err)?;
    }
    let blender_bridge = if run.blender_mcp {
        blender::check_connection()?;
        fs::write(
            pi.join("extensions/blender.ts"),
            include_str!("blender-extension.mjs"),
        )
        .map_err(err)?;
        Some(std::env::current_exe().map_err(err)?)
    } else {
        None
    };
    let mut local_models = Vec::new();
    if let Some(selections) = &run.selections {
        for choice in selections
            .iter()
            .filter(|choice| choice.provider == Provider::Local)
        {
            if !local_models.contains(&choice.model.as_str()) {
                local_models.push(choice.model.as_str());
            }
        }
    } else if let Some(model) = &run.model {
        local_models.push(model);
    }
    if !local_models.is_empty() {
        let catalog = local_catalog(endpoint).await?;
        let mut definitions = Vec::new();
        let mut overrides = serde_json::Map::new();
        for id in local_models {
            let model = catalog
                .iter()
                .find(|model| model["id"] == id)
                .ok_or_else(|| format!("The local endpoint does not list {id}."))?;
            if let (Some(selections), Some(support)) = (&run.selections, &mut run.image_inputs) {
                for (index, choice) in selections.iter().enumerate() {
                    if choice.provider == Provider::Local && choice.model == id {
                        support[index] = local_model_accepts_images(model);
                    }
                }
            }
            let (config, compaction) = local_model_config(id, model);
            definitions.push(config);
            overrides.insert(format!("spiral/{id}"), compaction);
        }
        save(
            &pi.join("models.json"),
            &json!({"providers": {"spiral": {
                "baseUrl": endpoint, "api": "openai-completions", "apiKey": "lm-studio",
                "models": definitions
            }}}),
        )?;
        save(
            &pi.join("settings.json"),
            &json!({"compaction": {
                "enabled": true, "modelOverrides": overrides
            }}),
        )?;
    }
    if needs_images && !run.image_inputs.is_some_and(|support| support[0]) {
        return Err("The Orchestrator model does not accept images. Select a vision-capable model in Models. Strata needs its vision encoder enabled for image input.".into());
    }
    fs::write(
        pi.join("extensions/delegate.ts"),
        include_str!("delegate.mjs"),
    )
    .map_err(err)?;
    fs::write(
        pi.join("extensions/workflow.ts"),
        include_str!("workflow.mjs"),
    )
    .map_err(err)?;
    if let Some(graph) = &run.graph {
        private_dir(&directory.join("checks"))?;
        save(
            &directory.join("check-config.json"),
            &json!({
                "ids": graph.check_ids(),
                "project": run.folder,
                "automatic": graph.automatic(),
                "launcher_required": graph.launcher_required()
            }),
        )?;
    }
    if let Err(error) = memory::prepare_mode(
        root,
        &directory,
        &run.folder,
        brief,
        !run.learning_paused && run.graph.is_none(),
    ) {
        eprintln!("Project recall unavailable: {error}");
    }
    let shell = directory.join("pane-shell");
    fs::write(&shell, "#!/bin/sh\nexec /bin/bash --norc \"$@\"\n").map_err(err)?;
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o700)).map_err(err)?;
    let config = directory.join("herdr.toml");
    // Start panes with a predictable prompt. Interactive shell plugins can intercept
    // the multiline command Herdr uses to launch an agent.
    let shell = serde_json::to_string(&shell).map_err(err)?;
    fs::write(&config, format!("onboarding = false\n[terminal]\ndefault_shell = {shell}\nshell_mode = \"non_login\"\n[update]\nversion_check = false\nmanifest_check = false\n[session]\nresume_agents_on_restore = true\nstartup_per_agent_delay_ms = 500\n")).map_err(err)?;

    let mut install = herdr_command();
    install
        .args(["integration", "install", "pi"])
        .env("PI_CODING_AGENT_DIR", &pi);
    output(install, Duration::from_secs(10)).await?;

    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(directory.join("herdr.log"))
        .map_err(err)?;
    let mut server = herdr_command();
    server
        .args(["--session", &run.id, "server"])
        .env("PI_CODING_AGENT_DIR", &pi)
        .env("PI_OFFLINE", "1")
        .env("HERDR_CONFIG_PATH", config)
        .env("SPIRAL_MAIL", directory.join("mail"))
        .env("SPIRAL_WEBSITE", website_state(root, &run.folder))
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(err)?)
        .stderr(log);
    server.env(
        "SPIRAL_LIVE_BLENDER",
        if run.blender_mcp { "1" } else { "0" },
    );
    server.env_remove("SPIRAL_BLENDER_BRIDGE");
    if let Some(executable) = blender_bridge {
        server.env("SPIRAL_BLENDER_BRIDGE", executable);
    }
    server.env_remove("OPENAI_API_KEY");
    if let Some(key) = openai_key {
        server.env("OPENAI_API_KEY", key);
    }
    server.process_group(0);
    let mut child = server.spawn().map_err(err)?;
    tauri::async_runtime::spawn(async move {
        let _ = child.wait().await;
    });

    let mut ready = false;
    for _ in 0..40 {
        if herdr(&run.id, &["workspace", "list"]).await.is_ok() {
            ready = true;
            break;
        }
        time::sleep(Duration::from_millis(100)).await;
    }
    if !ready {
        return Err(format!(
            "Herdr did not start. See {}",
            directory.join("herdr.log").display()
        ));
    }

    let folder = run
        .folder
        .to_str()
        .ok_or("Project path must be valid UTF-8.")?;
    let workspace = herdr_json(
        &run.id,
        &[
            "workspace",
            "create",
            "--cwd",
            folder,
            "--label",
            "SPIRAL",
            "--env",
            "SPIRAL_ROLE=orchestrator",
            "--no-focus",
        ],
    )
    .await?;
    run.panes[0] = field(&workspace["root_pane"], "pane_id")
        .map_err(|error| format!("{error}; workspace: {workspace}"))?;
    for (index, direction) in [(1, "right"), (2, "down")] {
        let role = format!("SPIRAL_ROLE={}", ROLES[index]);
        let split = herdr_json(
            &run.id,
            &[
                "pane",
                "split",
                &run.panes[index - 1],
                "--direction",
                direction,
                "--cwd",
                folder,
                "--env",
                &role,
                "--no-focus",
            ],
        )
        .await?;
        run.panes[index] =
            field(&split["pane"], "pane_id").map_err(|error| format!("{error}; split: {split}"))?;
    }
    for (pane, role) in run.panes.iter().zip(ROLES) {
        herdr(&run.id, &["pane", "rename", pane, role]).await?;
    }
    Ok(())
}

#[tauri::command]
async fn choose_work_folder(
    window: tauri::WebviewWindow,
    current: String,
) -> Result<Option<String>> {
    let mut dialog = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Choose work folder")
        .set_can_create_directories(true);
    let current = Path::new(&current);
    if current.is_absolute() && current.is_dir() {
        dialog = dialog.set_directory(current);
    }

    let (send, receive) = tokio::sync::oneshot::channel();
    dialog.pick_folder(move |path| {
        let _ = send.send(path);
    });
    let Some(path) = receive.await.map_err(err)? else {
        return Ok(None);
    };
    let path = path.into_path().map_err(err)?;
    path.into_os_string()
        .into_string()
        .map(Some)
        .map_err(|_| "Choose a folder whose path uses valid UTF-8.".into())
}

#[tauri::command]
fn list_profiles(app: tauri::State<'_, App>) -> Result<Vec<profiles::Profile>> {
    profiles::list(&app.root)
}

#[tauri::command]
async fn delete_profile(app: tauri::State<'_, App>, id: String) -> Result<()> {
    let _guard = app.gate.lock().await;
    profiles::delete(&app.root, &id)
}

#[tauri::command]
async fn import_profiles(
    app: tauri::State<'_, App>,
    window: tauri::WebviewWindow,
) -> Result<Vec<profiles::Profile>> {
    let (send, receive) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Import profile ZIPs")
        .add_filter("SPIRAL profile", &["zip"])
        .pick_files(move |paths| {
            let _ = send.send(paths);
        });
    let Some(paths) = receive.await.map_err(err)? else {
        return Ok(Vec::new());
    };
    let paths = paths
        .into_iter()
        .map(|path| path.into_path().map_err(err))
        .collect::<Result<Vec<_>>>()?;
    let _guard = app.gate.lock().await;
    profiles::import(&app.root, paths)
}

const PROFILE_PACK_PROMPT: &str = include_str!("../../docs/profile-pack-prompt.md");

#[tauri::command]
fn profile_pack_prompt() -> &'static str {
    PROFILE_PACK_PROMPT
}

#[tauri::command]
async fn download_profile_pack_prompt(window: tauri::WebviewWindow) -> Result<bool> {
    let (send, receive) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Save profile pack prompt")
        .set_file_name("spiral-profile-pack-prompt.md")
        .add_filter("Markdown", &["md"])
        .save_file(move |path| {
            let _ = send.send(path);
        });
    let Some(path) = receive.await.map_err(err)? else {
        return Ok(false);
    };
    fs::write(path.into_path().map_err(err)?, PROFILE_PACK_PROMPT).map_err(err)?;
    Ok(true)
}

async fn ensure_repository(folder: &Path) -> Result<()> {
    let git = |args: &[&str]| {
        let mut command = runtime_command("git");
        command
            .current_dir(folder)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env("LC_ALL", "C")
            .args(args);
        command
    };
    let status = git(&["rev-parse", "--is-inside-work-tree"])
        .output()
        .await
        .map_err(err)?;
    if status.status.success() && status.stdout.starts_with(b"true") {
        return Ok(());
    }
    if !String::from_utf8_lossy(&status.stderr).contains("not a git repository")
        || folder
            .ancestors()
            .any(|dir| dir.join(".git").try_exists().unwrap_or(true))
    {
        return Err(format!(
            "Choose a working project folder. Git could not open it. {}",
            String::from_utf8_lossy(&status.stderr)
        ));
    }
    let init = git(&["init", "--quiet"]).output().await.map_err(err)?;
    if !init.status.success() {
        return Err(format!(
            "Could not start Git in this folder. {}",
            String::from_utf8_lossy(&init.stderr)
        ));
    }
    Ok(())
}

fn automatic_advisor(models: Vec<String>) -> Option<ModelChoice> {
    // Prefer the requested release even when the provider adds a newer family.
    // Fall back only within the signed-in ChatGPT catalog.
    const PREFERRED: &str = "gpt-6.3-astra";
    let model = models
        .iter()
        .filter(|m| {
            m.starts_with("gpt-")
                && !["mini", "nano", "spark", "lite"]
                    .iter()
                    .any(|part| m.contains(part))
        })
        .max_by_key(|m| {
            let version = m.trim_start_matches("gpt-").split('-').next().unwrap_or("");
            (
                m.as_str() == PREFERRED,
                m.ends_with("-astra"),
                version
                    .split('.')
                    .map(|v| v.parse::<u32>().unwrap_or(0))
                    .collect::<Vec<_>>(),
                m.contains("codex"),
            )
        })
        .or_else(|| models.first())?;
    Some(ModelChoice {
        provider: Provider::Chatgpt,
        model: model.clone(),
    })
}

#[tauri::command]
async fn start(app: tauri::State<'_, App>, request: Request) -> Result<()> {
    if request
        .selections
        .iter()
        .any(|m| m.provider == Provider::Chatgpt)
    {
        return Err("Browser sign-in is for guidance only.".into());
    }
    if request.profile_ids.len() > 1 {
        return Err("Select at most one skills pack.".into());
    }
    let _guard = app.gate.lock().await;
    if app.active()?.is_some() {
        return Err("Stop the current run before starting another.".into());
    }
    if request.brief.trim().is_empty() || request.brief.len() > 48_000 {
        return Err("Enter a task of up to 12,000 characters.".into());
    }
    let folder = fs::canonicalize(&request.folder)
        .map_err(|error| format!("Could not open work folder {}: {error}", request.folder))?;
    if !folder.is_dir() || folder.parent().is_none() {
        return Err("Choose a project directory.".into());
    }
    let endpoint = request.endpoint.trim().trim_end_matches('/');
    let mut image_inputs = [false; 3];
    let openai_key = {
        let selections: Vec<&ModelChoice> = request
            .selections
            .iter()
            .filter(|choice| choice.provider == Provider::Openai)
            .collect();
        if selections.is_empty() {
            None
        } else {
            let openai = app.openai.lock().await;
            let profile = openai
                .as_ref()
                .ok_or("Connect OpenAI in Models before starting the run.")?;
            if let Some(choice) = selections
                .into_iter()
                .find(|choice| !profile.models.contains(&choice.model))
            {
                return Err(format!(
                    "The connected OpenAI project does not list {} for Pi.",
                    choice.model
                ));
            }
            for (index, choice) in request.selections.iter().enumerate() {
                if choice.provider == Provider::Openai {
                    image_inputs[index] = profile.image_models.contains(&choice.model);
                }
            }
            Some(profile.key.clone())
        }
    };
    let mut run = Run {
        id: format!("spiral-{}", Uuid::new_v4().simple()),
        folder,
        model: None,
        selections: Some(request.selections),
        panes: Default::default(),
        blender_mcp: request.blender_mcp,
        image_inputs: Some(image_inputs),
        profiles: Vec::new(),
        learning_paused: false,
        graph: None,
    };
    (run.learning_paused, run.graph) = glyphchain::run_settings(&app.root, &run.folder)?;
    if let Some(graph) = &mut run.graph {
        graph.advisor = if request.guidance_off {
            None
        } else {
            request.advisor
        };
        let automatic = graph.advisor.is_none() && !request.guidance_off;
        if automatic {
            graph.advisor = automatic_advisor(chatgpt::models(&app.root).await.unwrap_or_default());
        }
        if let Some(advisor) = graph.advisor() {
            match advisor.provider {
                Provider::Chatgpt => {
                    if !automatic && !chatgpt::models(&app.root).await?.contains(&advisor.model) {
                        return Err("Sign in with ChatGPT in Models or turn off guidance.".into());
                    }
                }
                Provider::Openai => {
                    if !app
                        .openai
                        .lock()
                        .await
                        .as_ref()
                        .is_some_and(|p| p.models.contains(&advisor.model))
                    {
                        return Err(
                            "Connect the selected OpenAI advisor in Models or turn off guidance."
                                .into(),
                        );
                    }
                }
                Provider::Local => {
                    if !local_catalog(endpoint)
                        .await?
                        .iter()
                        .any(|m| m["id"] == advisor.model)
                    {
                        return Err(
                            "The selected advisor is missing from the local model catalog.".into(),
                        );
                    }
                    graph.endpoint = endpoint.into();
                }
            }
        }
    }
    ensure_repository(&run.folder).await?;
    run.profiles = profiles::snapshot(&app.root, &app.root.join(&run.id), &request.profile_ids)?;
    let result = async {
        setup(
            &app.root,
            &mut run,
            endpoint,
            openai_key.as_deref(),
            &request.brief,
            !request.images.is_empty(),
        )
        .await?;
        let root = app.root.clone();
        let queued_run = run.clone();
        tauri::async_runtime::spawn_blocking(move || {
            App::enqueue_user(
                &root,
                &queued_run,
                "orchestrator".into(),
                request.brief,
                request.images,
            )
        })
        .await
        .map_err(err)??;
        save(&app.root.join("active.json"), &run)?;
        let _ = glyphchain::track_run(&app.root, &run);
        if !run.learning_paused {
            let (root, folder) = (app.root.clone(), run.folder.clone());
            tauri::async_runtime::spawn_blocking(move || {
                if let Err(error) = glyphchain::import_history(&root, &folder) {
                    eprintln!("Could not import historical knowledge: {error}");
                }
            });
        }
        Ok(())
    }
    .await;
    if result.is_err() {
        let _ = herdr(&run.id, &["server", "stop"]).await;
    } else {
        *app.delivery_error.lock().await = None;
    }
    result
}

// The trailing slash copies directory contents. Archive mode preserves links
// as links, including dangling links, and keeps executable permissions.
fn sync_project(source: &Path, destination: &Path) -> Result<()> {
    let output = std::process::Command::new("rsync")
        .args([
            "-a",
            "--checksum",
            "--delete",
            "--exclude=.git",
            "--exclude=node_modules",
            "--",
        ])
        .arg(source.join("."))
        .arg(destination)
        .output()
        .map_err(err)?;
    if !output.status.success() {
        return Err(format!(
            "Project copy failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

fn capture_project(source: &Path, target: &Path) -> Result<()> {
    if target.starts_with(source) {
        return Err("Choose a project folder separate from SPIRAL application data.".into());
    }
    private_dir(target.parent().ok_or("Invalid checkpoint location")?)?;
    let temporary = target.with_file_name(format!(".partial-{}", Uuid::new_v4()));
    private_dir(&temporary)?;
    if let Err(error) = sync_project(source, &temporary) {
        let _ = fs::remove_dir_all(temporary);
        return Err(error);
    }
    fs::rename(temporary, target).map_err(err)
}

#[tauri::command]
async fn revert_history(
    app: tauri::State<'_, App>,
    folder: String,
    checkpoint: String,
) -> Result<()> {
    let _guard = app.gate.lock().await;
    let folder = fs::canonicalize(folder).map_err(err)?;
    let entry = project_history(&app.root, &folder)?
        .into_iter()
        .find(|entry| entry.checkpoint.as_deref() == Some(&checkpoint))
        .ok_or("This entry has no project checkpoint.")?;
    let source = app.root.join(entry.checkpoint.unwrap());
    let current = app.active()?;
    if current.as_ref().is_some_and(|run| run.folder != folder) {
        return Err("The active project changed. Reopen History.".into());
    }
    if let Some(run) = current {
        if let Err(error) = herdr(&run.id, &["server", "stop"]).await {
            if !error.contains("not running") && !error.contains("no server") {
                return Err(error);
            }
        }
        fs::remove_file(app.root.join("active.json")).map_err(err)?;
        record_graph_event(
            &app.root,
            &run,
            "stopped",
            glyphchain::EventData {
                kind: "status".into(),
                role: "orchestrator".into(),
                title: "Run stopped".into(),
                detail: String::new(),
                task: String::new(),
                node: None,
                parent: None,
            },
        );
    }
    let backup = app
        .root
        .join("revert-backups")
        .join(Uuid::new_v4().to_string());
    capture_project(&folder, &backup)?;
    if let Err(error) = sync_project(&source, &folder) {
        sync_project(&backup, &folder).map_err(|rollback| {
            format!(
                "{error}. Recovery failed: {rollback}. Backup: {}",
                backup.display()
            )
        })?;
        return Err(error);
    }
    Ok(())
}

#[derive(Serialize)]
struct HistoryEntry {
    checkpoint: Option<String>,
    timestamp: u128,
    prompt: String,
    recipient: String,
    status: String,
    outcome: Option<String>,
}

// Legacy mail entries remain readable when no matching checkpoint exists.
fn project_history(root: &Path, folder: &Path) -> Result<Vec<HistoryEntry>> {
    let mut history = Vec::new();
    for run in fs::read_dir(root).map_err(err)?.flatten() {
        if !run.file_name().to_string_lossy().starts_with("spiral-") {
            continue;
        }
        let dir = run.path();
        let Some(work) = fs::read(dir.join("run-memory.json"))
            .ok()
            .and_then(|data| serde_json::from_slice::<memory::Work>(&data).ok())
        else {
            continue;
        };
        if work.project != folder {
            continue;
        }
        let Ok(mail) = fs::read_dir(dir.join("mail")) else {
            continue;
        };
        let mut paths: Vec<_> = mail.flatten().map(|entry| entry.path()).collect();
        paths.sort_unstable();
        let mut current: Option<HistoryEntry> = None;
        for path in paths {
            let Some(status @ ("json" | "submitting" | "sent" | "failed")) =
                path.extension().and_then(|s| s.to_str())
            else {
                continue;
            };
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some(timestamp) = id.split('-').next().and_then(|s| s.parse().ok()) else {
                continue;
            };
            let Some(message) = fs::read(&path)
                .ok()
                .and_then(|data| serde_json::from_slice::<Mail>(&data).ok())
            else {
                continue;
            };
            if message.sender == "user" {
                if let Some(entry) = current.take() {
                    history.push(entry);
                }
                let key = PathBuf::from(run.file_name()).join("checkpoints").join(id);
                current = Some(HistoryEntry {
                    checkpoint: root
                        .join(&key)
                        .is_dir()
                        .then(|| key.to_string_lossy().into_owned()),
                    timestamp,
                    prompt: message.message,
                    recipient: message.recipient,
                    status: status.to_owned(),
                    outcome: None,
                });
            } else if message.sender == "tester"
                && message.recipient == "orchestrator"
                && status == "sent"
            {
                let key = PathBuf::from(run.file_name()).join("checkpoints").join(id);
                if root.join(&key).is_dir() {
                    history.push(HistoryEntry {
                        timestamp,
                        checkpoint: Some(key.to_string_lossy().into_owned()),
                        prompt: "Tester report".into(),
                        recipient: "orchestrator".into(),
                        status: status.to_owned(),
                        outcome: Some(message.message.clone()),
                    });
                }
                if let Some(entry) = current.as_mut() {
                    entry.outcome = Some(message.message);
                }
            }
        }
        if let Some(entry) = current {
            history.push(entry);
        }
    }
    history.sort_by_key(|entry| std::cmp::Reverse(entry.timestamp));
    Ok(history)
}

#[tauri::command]
async fn history(app: tauri::State<'_, App>, folder: String) -> Result<Vec<HistoryEntry>> {
    let folder = if let Some(run) = app.active()? {
        run.folder
    } else {
        fs::canonicalize(folder)
            .map_err(|error| format!("Choose a work folder to view its history: {error}"))?
    };
    project_history(&app.root, &folder)
}

#[derive(Serialize)]
struct ProjectActivity {
    folder: PathBuf,
    entries: Vec<knowledge::Activity>,
    changes: Vec<glyphchain::changes::Note>,
}

#[tauri::command]
async fn knowledge_activity(
    app: tauri::State<'_, App>,
    folder: String,
) -> Result<Option<ProjectActivity>> {
    let root = app.root.clone();
    let active_folder = app.active()?.map(|run| run.folder);
    tauri::async_runtime::spawn_blocking(move || {
        let folder = match active_folder {
            Some(folder) => folder,
            None if folder.trim().is_empty() => return Ok(None),
            None => {
                let path = fs::canonicalize(&folder)
                    .map_err(|error| format!("Could not open the work folder: {error}"))?;
                if !path.is_dir() || path.parent().is_none() {
                    return Err("Choose a project directory.".into());
                }
                path
            }
        };
        let entries = knowledge::project_activity(&root, &folder)?;
        let changes = glyphchain::changes::notes(
            &glyphchain::db(&root)?,
            &glyphchain::project_key(&folder),
        )?;
        Ok(Some(ProjectActivity {
            folder,
            entries,
            changes,
        }))
    })
    .await
    .map_err(err)?
}

fn record_graph_event(root: &Path, run: &Run, key: &str, data: glyphchain::EventData) {
    glyphchain::event(root, run, key, data);
}

fn dashboard_project(app: &App, folder: &str) -> Result<Option<PathBuf>> {
    if let Some(run) = app.active()? {
        return Ok(Some(run.folder));
    }
    if folder.trim().is_empty() {
        return Ok(None);
    }
    let path = fs::canonicalize(folder).map_err(err)?;
    if !path.is_dir() || path.parent().is_none() {
        return Err("Choose a project directory.".into());
    }
    Ok(Some(path))
}

#[tauri::command]
async fn dashboard_snapshot(
    app: tauri::State<'_, App>,
    folder: String,
    selected: Option<String>,
    after: i64,
) -> Result<Option<glyphchain::Dashboard>> {
    let Some(project) = dashboard_project(&app, &folder)? else {
        return Ok(None);
    };
    let current = app.active()?.filter(|run| run.folder == project);
    let runtime = current.as_ref().map(|run| match &run.graph {
        Some(graph) => graph.status(run),
        None if run.learning_paused => "Learning paused".into(),
        None => "Previous run settings · start a new run for automatic tests".into(),
    });
    let active = current.map(|run| run.id);
    let root = app.root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        glyphchain::dashboard(&root, &project, active, selected, after).map(|mut view| {
            view.runtime = runtime;
            view
        })
    })
    .await
    .map_err(err)?
    .map(Some)
}

#[tauri::command]
async fn clear_all_memory(app: tauri::State<'_, App>, confirmation: String) -> Result<()> {
    let _guard = app.gate.lock().await;
    validate_reset(&app, &confirmation)?;
    let root = app.root.clone();
    tauri::async_runtime::spawn_blocking(move || glyphchain::clear_memory(&root))
        .await
        .map_err(err)?
}

fn validate_reset(app: &App, confirmation: &str) -> Result<()> {
    if confirmation != "CLEAR" {
        return Err("Type CLEAR to confirm.".into());
    }
    if app.active()?.is_some() || !app.verification_jobs.lock().map_err(err)?.is_empty() {
        return Err("Stop the active run and wait for checks and guidance to finish first.".into());
    }
    Ok(())
}

#[tauri::command]
async fn project_learning_settings(
    app: tauri::State<'_, App>,
    folder: String,
) -> Result<Option<glyphchain::Settings>> {
    let Some(project) = dashboard_project(&app, &folder)? else {
        return Ok(None);
    };
    let root = app.root.clone();
    tauri::async_runtime::spawn_blocking(move || glyphchain::project_settings(&root, &project))
        .await
        .map_err(err)?
        .map(Some)
}

#[tauri::command]
async fn dashboard_settings(
    app: tauri::State<'_, App>,
    folder: String,
    settings: glyphchain::Settings,
) -> Result<()> {
    let project = dashboard_project(&app, &folder)?.ok_or("Choose a project directory.")?;
    let root = app.root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        glyphchain::save_settings(&root, &project, settings)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn dashboard_review(
    app: tauri::State<'_, App>,
    folder: String,
    id: String,
    publication: Option<(String, String)>,
    archived: Option<bool>,
) -> Result<()> {
    let project = dashboard_project(&app, &folder)?.ok_or("Choose a project directory.")?;
    let root = app.root.clone();
    tauri::async_runtime::spawn_blocking(move || match archived {
        Some(archived) => glyphchain::archive(&root, &project, &id, archived),
        None => glyphchain::review(&root, &project, &id, publication),
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn snapshot(
    app: tauri::State<'_, App>,
    role: usize,
    dashboard: Option<bool>,
) -> Result<Value> {
    let Some(run) = app.active()? else {
        return Ok(Value::Null);
    };
    let pane = run.panes.get(role).ok_or("Invalid role")?;
    let agents = herdr_json(&run.id, &["agent", "list"]).await;
    if let Ok(agents) = &agents {
        glyphchain::statuses(&app.root, &run, &agents["agents"]);
    }
    let terminal = if agents.is_ok() && dashboard != Some(true) {
        herdr(
            &run.id,
            &[
                "pane", "read", pane, "--lines", "500", "--format", "ansi", "--raw",
            ],
        )
        .await
        .unwrap_or_else(|error| error)
    } else {
        String::new()
    };
    let directory = app.root.join(&run.id);
    let completion = verified_completion(&directory.join("mail"))?;
    let paused: Option<String> = fs::read(directory.join("paused.json"))
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok());
    let feedback = completion
        .as_deref()
        .and_then(|id| knowledge::feedback(&directory, id));
    let images: Vec<attachments::Image> = fs::read(directory.join("last-images.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    Ok(
        json!({"run": run, "agents": agents.as_ref().ok().and_then(|a| a["agents"].as_array()),
        "terminal": terminal, "completion": completion, "feedback": feedback, "images": images,
        "error": agents.err().or(app.delivery_error.lock().await.clone()).or(paused)}),
    )
}

#[tauri::command]
async fn rate_outcome(
    app: tauri::State<'_, App>,
    completion: String,
    accepted: bool,
) -> Result<()> {
    let _guard = app.gate.lock().await;
    let run = app.active()?.ok_or("There is no active run.")?;
    let directory = app.root.join(&run.id);
    if verified_completion(&directory.join("mail"))?.as_deref() != Some(&completion) {
        return Err("This verification has been superseded.".into());
    }
    save(
        &directory.join(format!("feedback-{completion}.json")),
        &accepted,
    )?;
    if run.graph.is_some() {
        glyphchain::rate(&app.root, &run, &completion, accepted)?;
    }
    Ok(())
}

#[tauri::command]
async fn completion_metrics(
    app: tauri::State<'_, App>,
    completion: String,
) -> Result<metrics::CompletionMetrics> {
    let run = app.active()?.ok_or("There is no active run.")?;
    let directory = app.root.join(run.id);
    tauri::async_runtime::spawn_blocking(move || {
        if verified_completion(&directory.join("mail"))?.as_deref() != Some(&completion) {
            return Err("The run has a newer assignment.".into());
        }
        metrics::collect(&directory, &completion)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn attachment_preview(app: tauri::State<'_, App>, id: Uuid) -> Result<String> {
    let run = app.active()?.ok_or("There is no active run.")?;
    attachments::preview(&app.root.join(run.id), id)
}

#[tauri::command]
async fn queue(
    app: tauri::State<'_, App>,
    recipient: String,
    message: String,
    images: Option<Vec<attachments::Upload>>,
) -> Result<()> {
    let _guard = app.gate.lock().await;
    let run = app.active()?.ok_or("Start a run first.")?;
    let root = app.root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        App::enqueue_user(&root, &run, recipient, message, images.unwrap_or_default())
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn stop(app: tauri::State<'_, App>) -> Result<()> {
    let _guard = app.gate.lock().await;
    if let Some(run) = app.active()? {
        if let Err(error) = herdr(&run.id, &["server", "stop"]).await {
            if !error.contains("not running") && !error.contains("no server") {
                return Err(error);
            }
        }
        if !run.learning_paused {
            let (root, folder) = (app.root.clone(), run.folder.clone());
            if let Err(error) = tauri::async_runtime::spawn_blocking(move || {
                glyphchain::import_history(&root, &folder)
            })
            .await
            .map_err(err)
            .and_then(|result| result)
            {
                eprintln!("Could not update project reports: {error}");
            }
        }
        fs::remove_file(app.root.join("active.json")).map_err(err)?;
    }
    Ok(())
}

#[tauri::command]
async fn attach(app: tauri::State<'_, App>) -> Result<()> {
    let run = app.active()?.ok_or("Start a run first.")?;
    open_terminal(
        &app,
        &run.folder,
        &app.root.join(&run.id),
        &["herdr", "--session", &run.id],
    )
    .await
}

fn launch_folder(app: &App, folder: &str) -> Result<PathBuf> {
    if let Some(run) = app.active()? {
        return Ok(run.folder);
    }
    let path =
        fs::canonicalize(folder).map_err(|error| format!("Could not open work folder: {error}"))?;
    if !path.is_dir() || path.parent().is_none() {
        return Err("Choose a project directory.".into());
    }
    Ok(path)
}

#[tauri::command]
async fn project_launcher(app: tauri::State<'_, App>, folder: String) -> Result<Option<String>> {
    if folder.trim().is_empty() && app.active()?.is_none() {
        return Ok(None);
    }
    let folder = launch_folder(&app, &folder)?;
    if !folder.join("start.sh").is_file() {
        return Ok(None);
    }
    if let Some(site) = live_website(&app.root, &folder) {
        return Ok(Some(if site == "starting" { "starting" } else { "live" }.into()));
    }
    Ok(Some(launcher_kind(&folder).into()))
}

fn launcher_kind(folder: &Path) -> &'static str {
    let cargo = fs::read_to_string(folder.join("Cargo.toml")).unwrap_or_default();
    let script = fs::read_to_string(folder.join("start.sh")).unwrap_or_default();
    if folder.join("src-tauri/tauri.conf.json").is_file()
        || cargo.contains("tauri")
        || script.contains("tauri dev")
    {
        "app"
    } else if cargo.contains("bevy")
        || script.contains("bevy")
        || script.contains("metal")
        || folder.join("Package.swift").is_file()
    {
        "app"
    } else if folder.join("package.json").is_file()
        || folder.join("index.html").is_file()
        || script.contains("http://")
        || script.contains("https://")
    {
        "website"
    } else {
        "project"
    }
}

#[tauri::command]
async fn launch_project(app: tauri::State<'_, App>, folder: String) -> Result<()> {
    let _guard = app.gate.lock().await;
    let folder = launch_folder(&app, &folder)?;
    if !folder.join("start.sh").is_file() {
        return Err("The project has no start.sh launcher.".into());
    }
    if launcher_kind(&folder) == "website" {
        let state = website_state(&app.root, &folder);
        let path = state.to_str().ok_or("Invalid website state path")?;
        let args = [
            "bash",
            "-c",
            include_str!("website.sh"),
            "spiral-website",
            path,
        ];
        open_terminal(&app, &folder, &app.root, &args).await
    } else {
        open_terminal(&app, &folder, &app.root, &["bash", "./start.sh"]).await
    }
}

// The terminal outlives individual agent runs. Share its status by canonical project path.
fn website_state(root: &Path, folder: &Path) -> PathBuf {
    use sha2::{Digest, Sha256};
    let key = Sha256::digest(folder.as_os_str().as_encoded_bytes());
    root.join(format!("website-{key:x}"))
}

fn live_website(root: &Path, folder: &Path) -> Option<String> {
    use rustix::process::{test_kill_process, Pid};
    let state = fs::read_to_string(website_state(root, folder)).ok()?;
    let mut fields = state.split_whitespace();
    let pid = fields.next()?.parse::<i32>().ok().filter(|pid| *pid > 0)?;
    test_kill_process(Pid::from_raw(pid)?).ok()?;
    let url = fields.next().filter(|value| {
        reqwest::Url::parse(value).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1"))
                && url.origin().ascii_serialization() == *value
        })
    });
    Some(url.unwrap_or("starting").to_owned())
}

#[cfg(target_os = "macos")]
fn write_terminal_launcher(file: &mut fs::File, folder: &Path, args: &[&str]) -> io::Result<()> {
    use std::{ffi::OsStr, io::Write, os::unix::ffi::OsStrExt};

    fn quote(script: &mut Vec<u8>, arg: &OsStr) {
        script.push(b'\'');
        for &byte in arg.as_bytes() {
            if byte == b'\'' {
                script.extend_from_slice(b"'\\''");
            } else {
                script.push(byte);
            }
        }
        script.push(b'\'');
    }

    let mut script = b"#!/bin/bash\n/bin/rm -f -- \"$0\"\n".to_vec();
    if let Some(path) = runtime_path() {
        script.extend_from_slice(b"export PATH=");
        quote(&mut script, &path);
        script.extend_from_slice(b":\"$PATH\"\n");
    }
    script.extend_from_slice(b"cd -- ");
    quote(&mut script, folder.as_os_str());
    script.extend_from_slice(b" || exit 1\nexec");
    for arg in args {
        script.push(b' ');
        quote(&mut script, OsStr::new(arg));
    }
    script.push(b'\n');
    file.write_all(&script)?;
    file.set_permissions(fs::Permissions::from_mode(0o700))
}

#[cfg(target_os = "macos")]
async fn open_terminal(_app: &App, folder: &Path, directory: &Path, args: &[&str]) -> Result<()> {
    let mut launcher = tempfile::Builder::new()
        .prefix("SPIRAL-")
        .suffix(".command")
        .tempfile_in(directory)
        .map_err(err)?;
    write_terminal_launcher(launcher.as_file_mut(), folder, args).map_err(err)?;
    // Terminal reads the launcher asynchronously. The script removes itself when it starts.
    let (_, path) = launcher.keep().map_err(err)?;
    let mut command = Command::new("/usr/bin/open");
    command.args(["-b", "com.apple.Terminal"]).arg(&path);
    if let Err(error) = output(command, Duration::from_secs(10)).await {
        let _ = fs::remove_file(&path);
        return Err(format!("Could not open Terminal: {error}"));
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
async fn open_terminal(_app: &App, folder: &Path, directory: &Path, args: &[&str]) -> Result<()> {
    let log_path = directory.join("terminal.log");
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&log_path)
        .map_err(|error| format!("Could not open {}: {error}", log_path.display()))?;
    let mut last_error = None;
    for (candidate, execute_flag) in [
        ("kitty", "-e"),
        ("foot", "-e"),
        ("alacritty", "-e"),
        ("gnome-terminal", "--"),
        ("konsole", "-e"),
        ("x-terminal-emulator", "-e"),
    ] {
        let mut terminal = runtime_command(candidate);
        terminal
            .current_dir(folder)
            .arg(execute_flag)
            .args(args)
            .stderr(log.try_clone().map_err(err)?);
        match terminal.spawn() {
            Ok(mut child) => {
                // Surface immediate launch failures while leaving a live terminal detached.
                if let Ok(status) = time::timeout(Duration::from_millis(250), child.wait()).await {
                    if !status.map_err(err)?.success() {
                        last_error = Some(format!(
                            "{candidate} could not start the terminal command. See {}.",
                            log_path.display()
                        ));
                        continue;
                    }
                } else {
                    tauri::async_runtime::spawn(async move {
                        let _ = child.wait().await;
                    });
                }
                return Ok(());
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("Could not open {candidate}: {error}")),
        }
    }
    Err(last_error.unwrap_or_else(|| "No supported terminal found.".into()))
}

fn main() {
    #[cfg(target_os = "macos")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--record-microphone")) {
        dictation::record_macos_microphone();
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--blender-mcp")) {
        if let Err(error) = blender::serve() {
            eprintln!("Blender MCP bridge: {error}");
            std::process::exit(1);
        }
        return;
    }
    // WebKitGTK SkiaGPUWorker can crash in NVIDIA EGL while repainting live panes.
    // Set this before Tauri starts WebKit or any runtime threads.
    #[cfg(target_os = "linux")]
    if Path::new("/sys/module/nvidia").exists()
        && std::env::var_os("WEBKIT_SKIA_ENABLE_CPU_RENDERING").is_none()
    {
        std::env::set_var("WEBKIT_SKIA_ENABLE_CPU_RENDERING", "1");
    }
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .on_window_event(|window, event| {
            if cfg!(target_os = "macos") && window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    if window.hide().is_ok() {
                        api.prevent_close();
                    }
                }
            }
        })
        .setup(|handle| {
            let root = handle.path().app_local_data_dir()?;
            private_dir(&root).map_err(io::Error::other)?;
            let instance = fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .mode(0o600)
                .open(root.join("instance.lock"))?;
            match instance.try_lock() {
                Ok(()) => {
                    handle.manage(instance);
                }
                Err(fs::TryLockError::WouldBlock) => {
                    eprintln!("SPIRAL is already open.");
                    handle.handle().exit(0);
                    return Ok(());
                }
                Err(error) => return Err(error.into()),
            }
            handle.manage(App {
                root,
                gate: Mutex::new(()),
                delivery_error: Mutex::new(None),
                openai: Mutex::new(None),
                verification_jobs: Default::default(),
                dictation: dictation::Dictation::default(),
            });
            let handle = handle.handle().clone();
            glyphchain::connect_dashboard(handle.clone());
            tauri::async_runtime::spawn(async move {
                let app = handle.state::<App>();
                let mut poll = time::interval(MAIL_INTERVAL);
                poll.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
                loop {
                    poll.tick().await;
                    let Ok(_guard) = app.gate.try_lock() else {
                        continue;
                    };
                    let Ok(Some(run)) = app.active() else {
                        continue;
                    };
                    match app.dispatch(&run).await {
                        Ok(true) => *app.delivery_error.lock().await = None,
                        Ok(false) => {}
                        Err(error) => *app.delivery_error.lock().await = Some(error),
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            models,
            connect_openai,
            chatgpt::chatgpt_guidance,
            openai_models,
            choose_work_folder,
            media::pick_media,
            list_profiles,
            delete_profile,
            import_profiles,
            profile_pack_prompt,
            download_profile_pack_prompt,
            start,
            audio::play_chime,
            dictation::dictation_options,
            dictation::download_whisper,
            dictation::set_dictation_openai_key,
            dictation::start_dictation,
            dictation::control_dictation,
            snapshot,
            history,
            revert_history,
            knowledge_activity,
            glyphchain::changes::learn_last_change,
            dashboard_snapshot,
            project_learning_settings,
            dashboard_settings,
            clear_all_memory,
            glyphchain::global::global_learning,
            glyphchain::global::summarize_learning,
            dashboard_review,
            code_workspace::open_code_project,
            code_workspace::list_code_directory,
            code_workspace::read_code_file,
            code_workspace::save_code_file,
            completion_metrics,
            host_platform,
            project_launcher,
            launch_project,
            rate_outcome,
            attachment_preview,
            queue,
            stop,
            attach
        ])
        .build(tauri::generate_context!())
        .expect("Could not run SPIRAL");

    app.run(|handle, event| {
        #[cfg(target_os = "macos")]
        if matches!(event, tauri::RunEvent::Reopen { .. }) {
            if let Some(window) = handle.get_webview_window("main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (handle, event);
    });
}

#[cfg(test)]
const LOCAL_TEST_ENDPOINT: &str = "http://127.0.0.1:1234/v1";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_site_is_scoped_to_the_project_and_local_server() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let project = root.join("one");
        let state = website_state(root, &project);
        let pid = std::process::id();
        fs::write(&state, format!("{pid} http://localhost:5173\n")).unwrap();
        assert_eq!(
            live_website(root, &project).as_deref(),
            Some("http://localhost:5173")
        );
        assert!(live_website(root, &root.join("two")).is_none());
        for url in ["", "https://example.org:5173", "http://localhost:5173/path"] {
            fs::write(&state, format!("{pid} {url}")).unwrap();
            assert_eq!(live_website(root, &project).as_deref(), Some("starting"));
        }
        fs::write(&state, "0 http://localhost:5173").unwrap();
        assert!(live_website(root, &project).is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn terminal_launcher_preserves_folder_and_argument_boundaries() -> Result<()> {
        let directory = tempfile::tempdir().map_err(err)?;
        let project = directory.path().join("Project's $folder");
        fs::create_dir(&project).map_err(err)?;
        let path = directory.path().join("SPIRAL test.command");
        let mut file = fs::File::create(&path).map_err(err)?;
        let argument = "argument's $(false)";
        let args = [
            "/bin/bash",
            "-c",
            "printf '%s\\n%s' \"$(pwd -P)\" \"$1\"",
            "--",
            argument,
        ];
        write_terminal_launcher(&mut file, &project, &args).map_err(err)?;
        drop(file);

        let result = std::process::Command::new("/bin/bash")
            .arg(&path)
            .output()
            .map_err(err)?;
        assert!(result.status.success());
        assert_eq!(
            String::from_utf8(result.stdout).map_err(err)?,
            format!(
                "{}\n{argument}",
                project.canonicalize().map_err(err)?.display()
            )
        );
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn checkpoint_restores_changed_and_deleted_files_and_removes_new_files() -> Result<()> {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let project = root.join("project");
        let snapshot = root.join("checkpoints/first");
        private_dir(&project)?;
        fs::write(project.join("changed"), "before").map_err(err)?;
        fs::write(project.join("deleted"), "original").map_err(err)?;
        capture_project(&project, &snapshot)?;
        fs::write(project.join("changed"), "after!").map_err(err)?;
        fs::remove_file(project.join("deleted")).map_err(err)?;
        fs::write(project.join("new"), "later").map_err(err)?;
        sync_project(&snapshot, &project)?;
        assert_eq!(fs::read(project.join("changed")).map_err(err)?, b"before");
        assert_eq!(fs::read(project.join("deleted")).map_err(err)?, b"original");
        assert!(!project.join("new").exists());
        fs::remove_dir_all(root).map_err(err)
    }

    #[test]
    fn retries_only_explicit_herdr_rejections() {
        assert!(prompt_rejected_before_delivery(
            r#"herdr: {"error":{"code":"agent_not_found","message":"target unavailable"}}"#
        ));
        assert!(prompt_rejected_before_delivery(
            r#"herdr: {"error":{"code":"agent_not_ready"}}"#
        ));
        assert!(!prompt_rejected_before_delivery(
            r#"herdr: {"error":{"code":"agent_prompt_stalled"}}"#
        ));
        assert!(!prompt_rejected_before_delivery("herdr timed out"));
    }

    #[test]
    fn completion_requires_a_delivered_report_for_the_latest_assignment() -> Result<()> {
        let root = std::env::temp_dir().join(format!("spiral-gate-test-{}", Uuid::new_v4()));
        private_dir(&root)?;
        let record = |name: &str, sender: &str, recipient: &str, assignment: Option<&str>| {
            save(
                &root.join(name),
                &Mail {
                    sender: sender.into(),
                    recipient: recipient.into(),
                    message: "test".into(),
                    verified_assignment: assignment.map(str::to_owned),
                    images: Vec::new(),
                },
            )
        };
        let result = (|| {
            record("100.sent", "builder", "tester", None)?;
            record("200.json", "tester", "orchestrator", Some("100"))?;
            assert_eq!(verified_completion(&root)?, None);
            fs::rename(root.join("200.json"), root.join("200.sent")).map_err(err)?;
            assert_eq!(verified_completion(&root)?.as_deref(), Some("200"));
            record("300.json", "user", "orchestrator", None)?;
            assert_eq!(verified_completion(&root)?, None);
            record("400.sent", "builder", "tester", None)?;
            record("500.sent", "tester", "orchestrator", Some("100"))?;
            assert_eq!(verified_completion(&root)?, None);
            record("600.sent", "tester", "orchestrator", Some("400"))?;
            assert_eq!(verified_completion(&root)?.as_deref(), Some("600"));
            Ok(())
        })();
        fs::remove_dir_all(&root).map_err(err)?;
        result
    }

    #[test]
    fn reserves_compaction_space_from_the_server_context_limit() {
        let (definition, compaction) = local_model_config(
            "example",
            &json!({
                "context_length": 32_768, "max_model_len": 131_072,
                "limit": {"context": 32_768, "output": 32_760}
            }),
        );
        assert_eq!(definition["contextWindow"], 32_768);
        assert_eq!(definition["maxTokens"], 10_922);
        assert_eq!(compaction["reserveTokens"], 16_383);
        assert_eq!(compaction["keepRecentTokens"], 5461);
    }

    #[test]
    fn uses_stratas_65536_token_context() {
        let model = json!({
            "context_length": 65_536,
            "max_model_len": 65_536,
            "max_context_length": 65_536,
            "limit": {"context": 65_536, "output": 65_528},
            "meta": {"n_ctx": 65_536}
        });
        let (definition, compaction) = local_model_config("qwen/qwen4-35b-a3b", &model);

        assert_eq!(advertised_context_window(&model), Some(65_536));
        assert_eq!(definition["contextWindow"], 65_536);
        assert_eq!(definition["maxTokens"], 16_384);
        assert_eq!(compaction["reserveTokens"], 27_306);
        assert_eq!(compaction["keepRecentTokens"], 6_000);
    }

    #[test]
    fn guidance_prefers_astra_63_only_when_listed() {
        for (ids, expected) in [
            (
                vec![
                    "gpt-6.2-astra",
                    "gpt-6.3-astra",
                    "gpt-7-sol",
                    "gpt-6.4-astra",
                ],
                "gpt-6.3-astra",
            ),
            (
                vec!["gpt-6-astra", "gpt-6.2-astra", "gpt-6.3-sol"],
                "gpt-6.2-astra",
            ),
            (vec!["gpt-6-sol"], "gpt-6-sol"),
        ] {
            let selection = automatic_advisor(ids.into_iter().map(String::from).collect()).unwrap();
            assert!(selection.provider == Provider::Chatgpt);
            assert_eq!(selection.model, expected);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn finder_path_prefers_installed_git_and_respects_custom_paths() {
        let finder = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"].map(PathBuf::from);
        let paths = add_package_bins(finder.to_vec());
        assert_eq!(paths[0], Path::new("/opt/homebrew/bin"));
        assert_eq!(paths[1], Path::new("/usr/local/bin"));
        assert_eq!(paths[2..], finder);

        let custom = ["/custom", "/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"]
            .map(PathBuf::from);
        assert_eq!(add_package_bins(custom.to_vec()), custom);
    }

    #[test]
    fn startup_uses_available_guidance_and_reuses_git() -> Result<()> {
        assert!(automatic_advisor(vec![]).is_none());
        assert_eq!(
            automatic_advisor(vec![
                "gpt-5.9".into(),
                "gpt-5.10".into(),
                "gpt-6-mini".into()
            ])
            .unwrap()
            .model,
            "gpt-5.10"
        );
        tauri::async_runtime::block_on(async {
            let temp = tempfile::tempdir().map_err(err)?;
            let root = temp.path().canonicalize().map_err(err)?;
            fs::write(root.join("main.js"), "source").map_err(err)?;
            ensure_repository(&root).await?;
            assert!(root.join(".git/HEAD").exists());
            assert!(!root.join(".git/index").exists());
            let child = root.join("child");
            fs::create_dir(&child).map_err(err)?;
            ensure_repository(&child).await?;
            ensure_repository(&root).await?;
            assert!(!child.join(".git").exists());
            Ok(())
        })
    }

    #[test]
    fn reset_requires_confirmation_and_idle_agents() -> Result<()> {
        let root = tempfile::tempdir().map_err(err)?;
        let app = App {
            root: root.path().to_owned(),
            gate: Mutex::new(()),
            delivery_error: Mutex::new(None),
            openai: Mutex::new(None),
            verification_jobs: Default::default(),
            dictation: Default::default(),
        };
        assert!(validate_reset(&app, "").is_err());
        validate_reset(&app, "CLEAR")?;
        app.verification_jobs.lock().unwrap().insert("job".into());
        assert!(validate_reset(&app, "CLEAR").is_err());
        app.verification_jobs.lock().unwrap().clear();
        fs::write(
            app.root.join("active.json"),
            r#"{"id":"spiral-test","folder":"/web","panes":["1","2","3"]}"#,
        )
        .map_err(err)?;
        assert!(app.active()?.is_some());
        assert!(validate_reset(&app, "CLEAR").is_err());
        Ok(())
    }

    include!("daylist_test.rs");

    #[test]
    #[ignore = "uses the configured Qwen server and temporary Git projects for both profiles"]
    fn live_glyphchain_verification() -> Result<()> {
        tauri::async_runtime::block_on(async {
            let root = tempfile::tempdir().map_err(err)?;
            let root = root.path().canonicalize().map_err(err)?;
            let app = App {
                root: root.clone(),
                gate: Mutex::new(()),
                delivery_error: Mutex::new(None),
                openai: Mutex::new(None),
                verification_jobs: Default::default(),
                dictation: dictation::Dictation::default(),
            };
            for (profile, target, content) in [
                ("vue3-pinia-flask-bun", "web-note.txt", "flask-fixture"),
                (profiles::RUST_VULKAN, "engine-note.txt", "vulkan-fixture"),
            ] {
                let folder = root.join(profile);
                private_dir(&folder)?;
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
                if profile == profiles::RUST_VULKAN {
                    fs::write(
                        folder.join("Cargo.lock"),
                        "[[package]]\nname = \"ash\"\nversion = \"0.38.0\"\n",
                    )
                    .map_err(err)?;
                } else {
                    fs::write(folder.join("package-lock.json"), r#"{"packages":{"node_modules/vue":{"version":"3.5.1"},"node_modules/pinia":{"version":"3.0.1"}}}"#).map_err(err)?;
                    fs::write(folder.join("requirements.txt"), "Flask==3.1.0\n").map_err(err)?;
                }
                git(&["add", "."])?;
                git(&[
                    "-c",
                    "user.name=SPIRAL Fixture",
                    "-c",
                    "user.email=fixture@example.invalid",
                    "commit",
                    "-qm",
                    "baseline",
                ])?;
                glyphchain::save_settings(&root, &folder, serde_json::from_value(json!({
                    "enabled": true, "vulkan_sdk": "1.4.321.1",
                    "checks": [{"id":"content","program":"/usr/bin/grep","args":["-Fx",content,target]}]
                })).map_err(err)?)?;
                let mut run = Run {
                    id: format!("spiral-{}", Uuid::new_v4().simple()),
                    folder: folder.clone(),
                    model: None,
                    selections: Some(std::array::from_fn(|_| ModelChoice {
                        provider: Provider::Local,
                        model: "qwen/qwen4-35b-a3b".into(),
                    })),
                    panes: Default::default(),
                    blender_mcp: false,
                    image_inputs: Some([false; 3]),
                    profiles: Vec::new(),
                    learning_paused: false,
                    graph: glyphchain::snapshot(&root, &folder)?,
                };
                run.profiles = profiles::snapshot(&root, &root.join(&run.id), &[profile.into()])?;
                let scenario = format!(
                    "This is a targeted SPIRAL workflow smoke test. Delegate to builder to create {target} containing exactly {content}, then have Tester run the approved content check and report verification. No application or launcher changes are needed."
                );
                let result = async {
                    setup(
                        &root,
                        &mut run,
                        crate::LOCAL_TEST_ENDPOINT,
                        None,
                        &scenario,
                        false,
                    )
                    .await?;
                    save(&root.join("active.json"), &run)?;
                    App::enqueue_user(
                        &app.root,
                        &run,
                        "orchestrator".into(),
                        scenario,
                        Vec::new(),
                    )?;
                    let queue = root.join(&run.id).join("mail");
                    time::timeout(Duration::from_secs(120), async {
                        loop {
                            app.dispatch(&run).await?;
                            if let Some(report) = verified_completion(&queue)? {
                                println!("{profile}: runtime verification completed for {report}");
                                break;
                            }
                            time::sleep(Duration::from_millis(150)).await;
                        }
                        Ok::<_, String>(())
                    })
                    .await
                    .map_err(err)??;
                    let conn = glyphchain::db(&root)?;
                    let lesson: String = conn
                        .query_row(
                            "SELECT lesson FROM lesson_evidence WHERE run=?1 LIMIT 1",
                            [&run.id],
                            |row| row.get(0),
                        )
                        .map_err(err)?;
                    glyphchain::review(
                        &root,
                        &folder,
                        &lesson,
                        Some((
                            "Exact file verification".into(),
                            "Check the complete fixture line.".into(),
                        )),
                    )?;
                    assert_eq!(
                        fs::read_to_string(folder.join(target)).map_err(err)?.trim(),
                        content
                    );
                    Ok::<_, String>(())
                }
                .await;
                let _ = herdr(&run.id, &["server", "stop"]).await;
                result?;
            }
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires Pi, Herdr and a local model server"]
    fn live_delegation() {
        tauri::async_runtime::block_on(async {
            let root = std::env::temp_dir().join(format!("spiral-test-{}", Uuid::new_v4()));
            let folder = root.join("project");
            private_dir(&folder).unwrap();
            let app = App {
                root: root.clone(),
                gate: Mutex::new(()),
                delivery_error: Mutex::new(None),
                openai: Mutex::new(None),
                verification_jobs: Default::default(),
                dictation: dictation::Dictation::default(),
            };
            let mut run = Run {
                id: format!("spiral-test-{}", Uuid::new_v4().simple()),
                folder,
                model: None,
                selections: Some(std::array::from_fn(|_| ModelChoice {
                    provider: Provider::Local,
                    model: "qwen/qwen4-35b-a3b".into(),
                })),
                panes: Default::default(),
                blender_mcp: false,
                image_inputs: Some([false; 3]),
                profiles: Vec::new(),
                learning_paused: false,
                graph: None,
            };
            let began = time::Instant::now();
            let result: Result<()> = async {
                setup(&root, &mut run, crate::LOCAL_TEST_ENDPOINT, None, "Smoke test", false).await?;
                // A short fixture still needs a cut point for the manual compaction check.
                let settings = root.join(&run.id).join("pi/settings.json");
                let mut config: Value = serde_json::from_slice(&fs::read(&settings).map_err(err)?).map_err(err)?;
                config["compaction"]["modelOverrides"]["spiral/qwen/qwen4-35b-a3b"]["keepRecentTokens"] = json!(50);
                save(&settings, &config)?;
                App::enqueue(&app.root, &run, &Mail {
                    sender: "user".into(), recipient: "orchestrator".into(),
                    message: "Smoke test. Call delegate with recipient builder and this assignment: create note.txt containing spiral, then call delegate with recipient tester and ask them to read the file and submit a passing report with report_verification. Only builder should write the file. Work stays inside this temporary directory.".into(),
                    verified_assignment: None,
                    images: Vec::new(),
                })?;
                let deadline = time::Instant::now() + Duration::from_secs(110);
                while time::Instant::now() < deadline {
                    app.dispatch(&run).await?;
                    if fs::read_to_string(run.folder.join("note.txt")).is_ok_and(|text| text.trim() == "spiral") {
                        let mail = root.join(&run.id).join("mail");
                        if let Some(id) = verified_completion(&mail)? {
                            let metrics = serde_json::to_value(metrics::collect(&root.join(&run.id), &id)?).map_err(err)?;
                            assert!(metrics["elapsed_ms"].as_u64().is_some_and(|value| value > 0));
                            assert!(metrics["output_tokens_per_second"].as_f64().is_some_and(|value| value > 0.0));
                            eprintln!("Orchestrator, builder and tester handoffs completed in {:.2?}; {metrics}", began.elapsed());
                            let live = herdr_json(&run.id, &["agent", "list"]).await?;
                            let tester = live["agents"].as_array().and_then(|agents| {
                                agents.iter().find(|agent| agent["pane_id"] == run.panes[2])
                            }).ok_or("Tester session missing")?;
                            if !ready_for_prompt(tester) {
                                time::sleep(MAIL_INTERVAL).await;
                                continue;
                            }
                            let session = PathBuf::from(field(&tester["agent_session"], "value")?);
                            herdr(&run.id, &["pane", "send-text", &run.panes[2], "/compact"]).await?;
                            herdr(&run.id, &["pane", "send-keys", &run.panes[2], "enter"]).await?;
                            let compact_deadline = time::Instant::now() + Duration::from_secs(10);
                            while time::Instant::now() < compact_deadline {
                                let text = fs::read_to_string(&session).map_err(err)?;
                                if text.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok())
                                    .any(|record| record["type"] == "compaction"
                                        && record["summary"].as_str().is_some_and(|summary|
                                            summary.contains("SPIRAL continuation checkpoint") && summary.contains("Latest assignment:")))
                                {
                                    let next = root.join("next");
                                    private_dir(&next)?;
                                    memory::prepare(&root, &next, &run.folder, "Continue the previous file check")?;
                                    let recalled = fs::read_to_string(next.join("run-memory.json")).map_err(err)?;
                                    assert!(recalled.contains("Verified:") && recalled.contains("note.txt"));
                                    eprintln!("Verified real Pi compaction and recall in a subsequent run");
                                    return Ok(());
                                }
                                time::sleep(MAIL_INTERVAL).await;
                            }
                            return Err("Pi did not save the workflow checkpoint during /compact".into());
                        }
                    }
                    time::sleep(MAIL_INTERVAL).await;
                }
                for pane in &run.panes {
                    eprintln!("{}", herdr(&run.id, &["pane", "read", pane, "--lines", "35", "--format", "text"]).await.unwrap_or_default());
                }
                Err("Timed out waiting for the tester report".into())
            }.await;
            let _ = herdr(&run.id, &["server", "stop"]).await;
            if result.is_ok() {
                fs::remove_dir_all(&root).unwrap();
            }
            result.unwrap_or_else(|error| panic!("{error}. Test state: {}", root.display()));
        });
    }
}
