use super::{err, Mail, Result};
use serde::Serialize;
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader},
    path::Path,
};

#[derive(Serialize)]
pub(super) struct CompletionMetrics {
    elapsed_ms: u64,
    output_tokens_per_second: Option<f64>,
}

fn mail_time(id: &str) -> Option<u64> {
    id.split('-').next()?.parse().ok()
}

pub(super) fn collect(run: &Path, completion: &str) -> Result<CompletionMetrics> {
    let finished = mail_time(completion).ok_or("The verification report has no timestamp.")?;
    let mut started = None;
    for entry in fs::read_dir(run.join("mail")).map_err(err)? {
        let path = entry.map_err(err)?.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("sent") {
            continue;
        }
        let Some(time) = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(mail_time)
            .filter(|time| *time <= finished && started.is_none_or(|earlier| *time > earlier))
        else {
            continue;
        };
        let mail: Mail = serde_json::from_slice(&fs::read(path).map_err(err)?).map_err(err)?;
        if mail.sender == "user" {
            started = Some(time);
        }
    }
    let started = started.ok_or("The run has no submitted user brief.")?;

    let mut usage = Usage::default();
    let sessions = run.join("pi").join("sessions");
    if let Ok(projects) = fs::read_dir(sessions) {
        for project in projects.flatten().filter(|entry| entry.path().is_dir()) {
            for session in fs::read_dir(project.path()).into_iter().flatten().flatten() {
                let path = session.path();
                if path.extension().and_then(|ext| ext.to_str()) == Some("jsonl") {
                    if let Ok(file) = File::open(path) {
                        usage.read(BufReader::new(file), started, finished);
                    }
                }
            }
        }
    }

    Ok(CompletionMetrics {
        elapsed_ms: finished - started,
        output_tokens_per_second: usage.rate(),
    })
}

#[derive(Default)]
struct Usage {
    output_tokens: u64,
    duration_ms: u64,
}

impl Usage {
    fn read(&mut self, input: impl BufRead, started: u64, finished: u64) {
        // Ignore a partial record if Pi is appending the final summary concurrently.
        for line in input.lines().map_while(io::Result::ok) {
            let Ok(entry) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let message = &entry["message"];
            if entry["type"] != "message" || message["role"] != "assistant" {
                continue;
            }
            let Some(time) = message["timestamp"].as_u64() else {
                continue;
            };
            if !(started..=finished).contains(&time) {
                continue;
            }
            if let (Some(tokens), Some(duration)) = (
                message["usage"]["output"].as_u64(),
                message["durationMs"]
                    .as_u64()
                    .filter(|duration| *duration > 0),
            ) {
                self.output_tokens += tokens;
                self.duration_ms += duration;
            }
        }
    }

    fn rate(&self) -> Option<f64> {
        (self.duration_ms > 0 && self.output_tokens > 0)
            .then(|| self.output_tokens as f64 * 1000.0 / self.duration_ms as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_throughput_by_turn_duration_and_excludes_other_cycles() {
        let data = r#"
{"type":"message","message":{"role":"assistant","timestamp":50,"usage":{"output":1000},"durationMs":1}}
{"type":"message","message":{"role":"assistant","timestamp":100,"usage":{"output":120},"durationMs":1000}}
{"type":"message","message":{"role":"assistant","timestamp":1500,"usage":{"output":180},"durationMs":2000}}
{"type":"message","message":{"role":"toolResult","timestamp":2500,"usage":{"output":900},"durationMs":1}}
{"type":"message","message":{"role":"assistant","timestamp":3000,"usage":{"output":200}}}
{"type":"message","message":{"role":"assistant","timestamp":6000,"usage":{"output":1000},"durationMs":1}}
{"type":"message"
"#;
        let mut usage = Usage::default();
        usage.read(data.as_bytes(), 100, 5000);
        assert_eq!(usage.rate(), Some(100.0));
    }
}
