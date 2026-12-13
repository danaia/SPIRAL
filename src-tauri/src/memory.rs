use super::{save, verified_completion, Mail, Result, ROLES};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    sync::LazyLock,
};

static SECRETS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?is)-----BEGIN[ A-Z]*PRIVATE KEY-----.*|",
        r"\b(?:sk|pk|rk)-[a-z0-9_-]{16,}|\bgh[pousr]_[a-z0-9]{20,}|",
        r"\bgithub_pat_[a-z0-9_]{20,}|\bAKIA[0-9A-Z]{16}\b|\bxox[abprs]-[a-z0-9-]{10,}|",
        r"\bBearer\s+[a-z0-9._-]{12,}|\b[a-f0-9]{48,}\b|",
        r#"\b(?:password|passwd|passphrase|secret|token|api[_ -]?key)\s*["']?\s*(?:is\b|[:=])\s*(?:"[^"]*"|'[^']*'|\S+)"#,
    )).expect("valid secret redaction pattern")
});

pub(super) fn redact(text: &str) -> std::borrow::Cow<'_, str> {
    SECRETS.replace_all(text, "[hidden]")
}

pub(super) fn clean(text: &str, limit: usize) -> String {
    redact(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(limit)
        .collect()
}

#[derive(Deserialize, Serialize)]
pub(super) struct Work {
    pub(super) project: PathBuf,
    brief: String,
    #[serde(default)]
    recall: String,
}

#[cfg(test)]
pub(super) fn prepare(root: &Path, directory: &Path, project: &Path, brief: &str) -> Result<()> {
    prepare_mode(root, directory, project, brief, true)
}

pub(super) fn prepare_mode(
    root: &Path,
    directory: &Path,
    project: &Path,
    brief: &str,
    legacy: bool,
) -> Result<()> {
    if !legacy {
        return save(
            &directory.join("run-memory.json"),
            &Work {
                project: project.to_owned(),
                brief: clean(brief, 1200),
                recall: String::new(),
            },
        );
    }
    let mut candidates = Vec::new();
    let terms = keywords(brief);
    let mut runs = crate::glyphchain::memory_runs(root)?;
    runs.sort_unstable_by_key(|entry| {
        std::cmp::Reverse(
            entry
                .metadata()
                .ok()
                .and_then(|metadata| metadata.modified().ok()),
        )
    });
    for entry in runs.into_iter().take(100) {
        let path = entry.path();
        if path == directory {
            continue;
        }
        let Some(memory) = recall_run(&path, project) else {
            continue;
        };
        let score = keywords(&memory).intersection(&terms).count();
        candidates.push((score, memory));
    }
    // Stable sorting retains recency for equal overlap.
    candidates.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let recall = candidates
        .into_iter()
        .take(3)
        .map(|(_, item)| item)
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .take(1400)
        .collect();
    save(
        &directory.join("run-memory.json"),
        &Work {
            project: project.to_owned(),
            brief: clean(brief, 1200),
            recall,
        },
    )
}

fn keywords(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 4)
        .map(str::to_lowercase)
        .collect()
}

fn recall_run(run: &Path, project: &Path) -> Option<String> {
    let mail_dir = run.join("mail");
    let mut paths: Vec<_> = fs::read_dir(&mail_dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("sent"))
        .collect();
    paths.sort_unstable();
    let mail: Vec<(PathBuf, Mail)> = paths
        .into_iter()
        .filter_map(|path| {
            let message = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
            Some((path, message))
        })
        .collect();
    let stored = fs::read(run.join("run-memory.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Work>(&bytes).ok());
    let folder = stored
        .as_ref()
        .map(|work| work.project.clone())
        .or_else(|| old_project(run))?;
    if folder != project {
        return None;
    }
    let brief = mail
        .iter()
        .rfind(|(_, item)| item.sender == "user")
        .map(|(_, item)| clean(&item.message, 220))
        .or_else(|| stored.map(|work| clean(&work.brief, 220)))?;
    let completion = verified_completion(&mail_dir).ok().flatten();
    let report = mail
        .iter()
        .rev()
        .find(|(_, item)| item.sender == "tester" && item.recipient == "orchestrator");
    let details = report
        .map(|(path, item)| {
            let status = if path.file_stem().and_then(|name| name.to_str()) == completion.as_deref()
            {
                match super::knowledge::feedback(run, completion.as_deref().unwrap_or_default()) {
                    Some(false) => "User rejected the verified result",
                    Some(true) => "User confirmed the verified result",
                    None => "Verified",
                }
            } else {
                "Tester report (unverified)"
            };
            format!("{status}: {}", clean(&item.message, 270))
        })
        .or_else(|| {
            ROLES
                .iter()
                .filter_map(|role| {
                    fs::read_to_string(run.join(format!("{role}-checkpoint.txt"))).ok()
                })
                .last()
                .map(|checkpoint| format!("Checkpoint (unfinished): {}", clean(&checkpoint, 220)))
        })
        .unwrap_or_else(|| "No verification recorded.".into());
    Some(format!(
        "- {}: {brief}. {details}",
        run.file_name()?.to_string_lossy()
    ))
}

fn old_project(run: &Path) -> Option<PathBuf> {
    for project in fs::read_dir(run.join("pi/sessions")).ok()?.flatten() {
        let Ok(sessions) = fs::read_dir(project.path()) else {
            continue;
        };
        for session in sessions.flatten() {
            let path = session.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
                continue;
            }
            let Ok(file) = File::open(path) else { continue };
            let Some(Ok(header)) = BufReader::new(file).lines().next() else {
                continue;
            };
            let Ok(value) = serde_json::from_str::<Value>(&header) else {
                continue;
            };
            if value["type"] == "session" {
                if let Some(cwd) = value["cwd"].as_str() {
                    return Some(PathBuf::from(cwd));
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{err, private_dir};

    #[test]
    fn recalls_only_the_same_project_and_redacts_previous_briefs() -> Result<()> {
        let root = std::env::temp_dir().join(format!("spiral-memory-{}", uuid::Uuid::new_v4()));
        let project = root.join("project");
        let other = root.join("other-project");
        let current = root.join("current");
        private_dir(&current)?;
        let outcome = (|| {
            for (id, folder, brief) in [
                (
                    "spiral-1",
                    &project,
                    "Keep lint green. api_key=secret-example",
                ),
                ("spiral-2", &other, "Cross-project data must stay private"),
            ] {
                let run = root.join(id);
                private_dir(&run.join("mail"))?;
                save(
                    &run.join("run-memory.json"),
                    &Work {
                        project: folder.clone(),
                        brief: brief.into(),
                        recall: String::new(),
                    },
                )?;
            }
            prepare(&root, &current, &project, "Check lint again")?;
            let work: Work =
                serde_json::from_slice(&fs::read(current.join("run-memory.json")).map_err(err)?)
                    .map_err(err)?;
            assert!(work.recall.contains("Keep lint green") && work.recall.contains("[hidden]"));
            assert!(
                !work.recall.contains("secret-example") && !work.recall.contains("Cross-project")
            );
            crate::glyphchain::clear_memory(&root)?;
            prepare(&root, &current, &project, "Check lint again")?;
            let after: Work =
                serde_json::from_slice(&fs::read(current.join("run-memory.json")).map_err(err)?)
                    .map_err(err)?;
            assert!(!after.recall.contains("Keep lint green"));
            assert!(root.join("spiral-1/run-memory.json").exists());
            Ok(())
        })();
        fs::remove_dir_all(&root).map_err(err)?;
        outcome
    }
}
