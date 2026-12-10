//! Project-local context → approach → outcome graph, projected from durable sent mail.
use crate::{memory::clean, Mail};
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

struct Observation {
    context: BTreeSet<String>,
    actions: BTreeSet<String>,
    approach: String,
    evidence: String,
    reward: i32,
}

#[derive(Default)]
struct Graph {
    observations: Vec<Observation>,
    // Inverted edges from task concepts to the observations that reinforce an approach.
    by_concept: BTreeMap<String, Vec<usize>>,
}

impl Graph {
    fn learn(&mut self, task: &str, approach: &str, evidence: &str, reward: i32) {
        let context = concepts(task);
        for term in &context {
            self.by_concept
                .entry(term.clone())
                .or_default()
                .push(self.observations.len());
        }
        self.observations.push(Observation {
            context,
            actions: concepts(approach),
            approach: approach.into(),
            evidence: evidence.into(),
            reward,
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
            let weighted_reward = similarity * f64::from(example.reward);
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
            *score *= 1.0 + value * f64::from(example.reward.signum());
        }
        candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut lines = Vec::new();
        for positive in [true, false] {
            if let Some((_, example)) = candidates
                .iter()
                .find(|(_, ex)| (ex.reward > 0) == positive)
            {
                let label = if positive {
                    "Previously successful"
                } else {
                    "Previous failure to account for"
                };
                lines.push(format!(
                    "{label}: {}\nOutcome: {}",
                    example.approach, example.evidence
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
                let reward = if verified {
                    match feedback(directory, id) {
                        Some(true) => 3,
                        Some(false) => -3,
                        None => 1,
                    }
                } else if recipient == "builder" {
                    -1
                } else {
                    continue;
                };
                let evidence = if verified && reward < 0 {
                    format!(
                        "User rejected the tester's report: {}",
                        clean(&mail.message, 300)
                    )
                } else {
                    clean(&mail.message, 300)
                };
                graph.learn(&task, &approach, &evidence, reward);
            }
            _ => {}
        }
    }
}

pub fn recall(root: &Path, project: &Path, query: &str) -> String {
    let mut graph = Graph::default();
    let Ok(entries) = fs::read_dir(root) else {
        return String::new();
    };
    let mut runs: Vec<_> = entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("spiral-"))
        .map(|e| e.path())
        .collect();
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
    graph.recall(query)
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
        for (id, sender, recipient, message, link) in [
            ("1", "user", "orchestrator", "resize swapchain", None),
            ("2", "builder", "tester", "reuse framebuffer", None),
            ("3", "tester", "builder", "stale extent after resize", None),
            ("4", "builder", "tester", "recreate framebuffer", None),
            ("5", "tester", "orchestrator", "resize passed", Some("4")),
        ] {
            save(&queue.join(format!("{id}.sent")), &json!({ "sender":sender,"recipient":recipient,"message":message,"verified_assignment":link })).unwrap();
        }
        let recall_engine = || recall(&root, Path::new("/engine"), "resize swapchain");
        let lessons = recall_engine();
        assert!(lessons.contains("Previously successful: recreate framebuffer"));
        assert!(lessons.contains("Previous failure to account for: reuse framebuffer"));
        assert!(recall(&root, Path::new("/other"), "resize").is_empty());
        assert!(recall(&root, Path::new("/engine"), "typography").is_empty());
        save(&run.join("feedback-5.json"), &false).unwrap();
        assert!(!recall_engine().contains("Previously successful"));
        save(&run.join("feedback-5.json"), &true).unwrap();
        assert_eq!(recall_engine(), lessons);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn repeated_contextual_rewards_change_the_preferred_approach() {
        let mut g = Graph::default();
        g.learn("resize window", "strategy alpha", "a", 1);
        g.learn("resize window", "strategy beta", "b", 1);
        assert!(g.recall("resize").contains("strategy alpha"));
        g.learn("resize window", "strategy beta", "confirmed", 3);
        assert!(g.recall("resize").contains("strategy beta"));
    }
}
