//! Project-local context → approach → outcome graph, projected from durable sent mail.
use crate::{memory::clean, Mail, Result};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

fn concepts(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|word| word.len() >= 3)
        .map(str::to_lowercase)
        .filter(|w| {
            !matches!(
                w.as_str(),
                "the"
                    | "and"
                    | "for"
                    | "with"
                    | "this"
                    | "from"
                    | "that"
                    | "task"
                    | "please"
                    | "should"
                    | "check"
                    | "checks"
                    | "builder"
                    | "tester"
                    | "files"
                    | "pass"
                    | "status"
                    | "ready"
                    | "hidden"
            )
        })
        .take(160)
        .collect()
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Verified,
    RepairRequested,
    UserConfirmed,
    UserRejected,
}

impl Outcome {
    fn reward(self) -> i32 {
        match self {
            Self::Verified => 1,
            Self::RepairRequested => -1,
            Self::UserConfirmed => 3,
            Self::UserRejected => -3,
        }
    }
}

#[derive(Serialize)]
pub struct Activity {
    run: String,
    report: String,
    timestamp: Option<u64>,
    task: String,
    approach: String,
    evidence: String,
    outcome: Outcome,
}

struct Observation {
    context: BTreeSet<String>,
    actions: BTreeSet<String>,
    activity: Activity,
}

#[derive(Default)]
struct Graph {
    observations: Vec<Observation>,
    // Inverted edges from task concepts to the observations that reinforce an approach.
    by_concept: BTreeMap<String, Vec<usize>>,
}

impl Graph {
    fn learn(&mut self, activity: Activity) {
        let context = concepts(&activity.task);
        for term in &context {
            self.by_concept
                .entry(term.clone())
                .or_default()
                .push(self.observations.len());
        }
        self.observations.push(Observation {
            context,
            actions: concepts(&activity.approach),
            activity,
        });
    }

    fn recall(&self, query: &str) -> String {
        let terms = concepts(query);
        let mut overlaps = BTreeMap::<usize, usize>::new();
        for term in &terms {
            if let Some(ids) = self.by_concept.get(term) {
                for id in ids {
                    *overlaps.entry(*id).or_default() += 1;
                }
            }
        }
        let mut candidates = Vec::new();
        let mut rewards = BTreeMap::new();
        for (id, overlap) in overlaps {
            let example = &self.observations[id];
            if example.actions.is_empty() {
                continue;
            }
            let similarity =
                overlap as f64 / (example.context.len() + terms.len() - overlap) as f64;
            let weighted_reward = similarity * f64::from(example.activity.outcome.reward());
            for action in &example.actions {
                let (sum, weight) = rewards.entry(action).or_insert((0.0, 0.0));
                *sum += weighted_reward;
                *weight += weighted_reward.abs();
            }
            candidates.push((similarity, example));
        }
        // Estimate the value of each approach in the new prompt's context.
        for (score, example) in &mut candidates {
            let value = example
                .actions
                .iter()
                .map(|action| {
                    let (sum, weight) = rewards[action];
                    sum / (1.0 + weight)
                })
                .sum::<f64>()
                / example.actions.len() as f64;
            *score *= 1.0 + value * f64::from(example.activity.outcome.reward().signum());
        }
        candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut lines = Vec::new();
        for positive in [true, false] {
            if let Some((_, example)) = candidates
                .iter()
                .find(|(_, ex)| (ex.activity.outcome.reward() > 0) == positive)
            {
                let label = if positive {
                    "Previously successful"
                } else {
                    "Previous failure to account for"
                };
                lines.push(format!(
                    "{label}: {}\nOutcome: {}",
                    example.activity.approach, example.activity.evidence
                ));
            }
        }
        lines.join("\n")
    }
}

pub fn feedback(directory: &Path, report: &str) -> Option<bool> {
    serde_json::from_slice(&fs::read(directory.join(format!("feedback-{report}.json"))).ok()?).ok()
}

fn observe_run(graph: &mut Graph, directory: &Path) {
    let Some(run) = directory.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    let Ok(entries) = fs::read_dir(directory.join("mail")) else {
        return;
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "sent"))
        .collect();
    paths.sort();
    let mut task = String::new();
    let mut assignment = None;
    for path in paths {
        let Some(mail) = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Mail>(&b).ok())
        else {
            continue;
        };
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        match (mail.sender.as_str(), mail.recipient.as_str()) {
            ("user", _) => {
                task = clean(&mail.message, 480);
                assignment = None;
            }
            ("orchestrator", "builder") => {
                assignment = None;
            }
            ("builder", "tester") => {
                assignment = Some((id.to_owned(), clean(&mail.message, 420)));
            }
            ("tester", recipient) => {
                let Some((assigned, approach)) = assignment.take() else {
                    continue;
                };
                let verified = recipient == "orchestrator"
                    && mail.verified_assignment.as_deref() == Some(&assigned);
                let outcome = if verified {
                    match feedback(directory, id) {
                        Some(true) => Outcome::UserConfirmed,
                        Some(false) => Outcome::UserRejected,
                        None => Outcome::Verified,
                    }
                } else if recipient == "builder" {
                    Outcome::RepairRequested
                } else {
                    continue;
                };
                let evidence = if matches!(outcome, Outcome::UserRejected) {
                    format!(
                        "User rejected the tester's report: {}",
                        clean(&mail.message, 300)
                    )
                } else {
                    clean(&mail.message, 300)
                };
                graph.learn(Activity {
                    run: run.into(),
                    report: id.into(),
                    timestamp: id.split('-').next().and_then(|part| part.parse().ok()),
                    task: task.clone(),
                    approach,
                    evidence,
                    outcome,
                });
            }
            _ => {}
        }
    }
}

fn load_graph(root: &Path, project: &Path) -> Result<Graph> {
    let mut graph = Graph::default();
    let mut runs = crate::glyphchain::memory_runs(root)?
        .into_iter()
        .map(|e| e.path())
        .collect::<Vec<_>>();
    runs.sort();
    for run in runs {
        let same_project = fs::read(run.join("run-memory.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<crate::memory::Work>(&bytes).ok())
            .is_some_and(|w| w.project == project);
        if same_project {
            observe_run(&mut graph, &run);
        }
    }
    Ok(graph)
}

pub fn recall(root: &Path, project: &Path, query: &str) -> String {
    load_graph(root, project).map_or_else(|_| String::new(), |graph| graph.recall(query))
}

pub fn project_activity(root: &Path, project: &Path) -> Result<Vec<Activity>> {
    let mut activity: Vec<_> = load_graph(root, project)?
        .observations
        .into_iter()
        .rev()
        .map(|observation| observation.activity)
        .collect();
    activity.sort_by_key(|entry| std::cmp::Reverse(entry.timestamp));
    Ok(activity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{private_dir, save};
    use serde_json::json;

    #[test]
    fn learns_only_linked_project_outcomes_and_replays_corrected_feedback() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let run = root.join("spiral-fixture");
        let queue = run.join("mail");
        private_dir(&queue).unwrap();
        save(
            &run.join("run-memory.json"),
            &json!({"project":"/engine","brief":"resize window"}),
        )
        .unwrap();
        let other_run = root.join("spiral-other");
        private_dir(&other_run.join("mail")).unwrap();
        save(
            &other_run.join("run-memory.json"),
            &json!({"project":"/other","brief":"private task"}),
        )
        .unwrap();
        for (id, sender, recipient, message, link) in [
            (
                "1",
                "user",
                "orchestrator",
                "resize swapchain token=private-value",
                None,
            ),
            ("2", "builder", "tester", "reuse framebuffer", None),
            ("3", "tester", "builder", "stale extent after resize", None),
            ("4", "builder", "tester", "recreate framebuffer", None),
            ("5", "tester", "orchestrator", "resize passed", Some("4")),
            ("6", "builder", "tester", "untested approach", None),
            ("7", "tester", "orchestrator", "wrong assignment", Some("2")),
        ] {
            let mail = json!({ "sender":sender,"recipient":recipient,"message":message,"verified_assignment":link });
            save(&queue.join(format!("{id}.sent")), &mail).unwrap();
            save(&other_run.join("mail").join(format!("{id}.sent")), &mail).unwrap();
        }
        let activity = || project_activity(&root, Path::new("/engine")).unwrap();
        let entries = activity();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].run, "spiral-fixture");
        assert_eq!(entries[0].report, "5");
        assert_eq!(entries[0].timestamp, Some(5));
        assert_eq!(entries[0].task, "resize swapchain [hidden]");
        assert!(matches!(entries[0].outcome, Outcome::Verified));
        assert!(matches!(entries[1].outcome, Outcome::RepairRequested));
        let other = project_activity(&root, Path::new("/other")).unwrap();
        assert_eq!(other.len(), 2);
        assert!(other.iter().all(|entry| entry.run == "spiral-other"));
        assert!(project_activity(&root, Path::new("/unused"))
            .unwrap()
            .is_empty());
        let recall_engine = || recall(&root, Path::new("/engine"), "resize swapchain");
        let lessons = recall_engine();
        assert!(lessons.contains("Previously successful: recreate framebuffer"));
        assert!(lessons.contains("Previous failure to account for: reuse framebuffer"));
        assert!(recall(&root, Path::new("/engine"), "typography").is_empty());
        save(&run.join("feedback-5.json"), &false).unwrap();
        assert!(matches!(activity()[0].outcome, Outcome::UserRejected));
        assert!(!recall_engine().contains("Previously successful"));
        save(&run.join("feedback-5.json"), &true).unwrap();
        assert!(matches!(activity()[0].outcome, Outcome::UserConfirmed));
        assert_eq!(recall_engine(), lessons);
        crate::glyphchain::clear_memory(&root).unwrap();
        assert!(activity().is_empty());
        assert!(recall_engine().is_empty());
        crate::glyphchain::import_history(&root, Path::new("/engine")).unwrap();
        let conn = crate::glyphchain::db(&root).unwrap();
        assert_eq!(
            conn.query_row("SELECT count(*) FROM historical", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn repeated_contextual_rewards_change_the_preferred_approach() {
        let mut g = Graph::default();
        let activity = |approach: &str, evidence: &str, outcome| Activity {
            run: String::new(),
            report: String::new(),
            timestamp: None,
            task: "resize window".into(),
            approach: approach.into(),
            evidence: evidence.into(),
            outcome,
        };
        g.learn(activity("strategy alpha", "a", Outcome::Verified));
        g.learn(activity("strategy beta", "b", Outcome::Verified));
        assert!(g.recall("resize").contains("strategy alpha"));
        g.learn(activity(
            "strategy beta",
            "confirmed",
            Outcome::UserConfirmed,
        ));
        assert!(g.recall("resize").contains("strategy beta"));
    }
}
