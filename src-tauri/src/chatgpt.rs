use crate::{private_dir, runtime_command, runtime_path, App, Result};
use serde_json::{json, Value};
use std::{env, path::Path, process::Stdio, time::Duration};
use tokio::{io::AsyncWriteExt, time::timeout};

static LOGIN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn bridge(root: &Path, input: Value, seconds: u64) -> Result<Value> {
    let directory = root.join("guidance");
    private_dir(&directory)?;
    let sdk = env::split_paths(&runtime_path().unwrap_or_default())
        .filter_map(|dir| dir.join("pi").canonicalize().ok())
        .find_map(|cli| {
            cli.ancestors()
                .find(|p| p.ends_with("pi-coding-agent"))
                .map(|p| p.join("dist/index.js"))
        })
        .filter(|p| p.is_file())
        .ok_or("Install the Pi Node runtime with ModelRuntime support to use ChatGPT.")?;
    let mut child = runtime_command("node")
        .current_dir(&directory)
        .env("PI_CODING_AGENT_DIR", &directory)
        .env_remove("OPENAI_API_KEY")
        .env_remove("CODEX_API_KEY")
        .env_remove("NODE_OPTIONS")
        .args(["--input-type=module", "-e", include_str!("chatgpt.mjs")])
        .arg(sdk)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Unable to start Pi's Node runtime.")?;
    child
        .stdin
        .take()
        .ok_or("Missing input pipe")?
        .write_all(input.to_string().as_bytes())
        .await
        .map_err(|_| "Unable to contact Pi.")?;
    let output = timeout(Duration::from_secs(seconds), child.wait_with_output())
        .await
        .map_err(|_| "ChatGPT timed out. Please try again.")?
        .map_err(|_| "Pi could not finish the request.")?;
    if !output.status.success() {
        return Err("ChatGPT connection failed. Check the Pi runtime and retry browser sign-in with localhost port 1455 available.".into());
    }
    serde_json::from_slice(&output.stdout).map_err(|_| "Unexpected Pi response.".into())
}

#[derive(Default, serde::Deserialize, serde::Serialize)]
pub(crate) struct Catalog {
    ids: Vec<String>,
    refreshed: bool,
    #[serde(default)]
    automatic: Option<String>,
}

async fn catalog(root: &Path, action: &str) -> Result<Catalog> {
    if action == "status" && !root.join("guidance/auth.json").exists() {
        return Ok(Catalog::default());
    }
    let _guard = LOGIN.lock().await;
    let mut catalog: Catalog = serde_json::from_value(
        bridge(
            root,
            json!({"action":action}),
            if action == "login" { 190 } else { 14 },
        )
        .await?,
    )
    .map_err(crate::err)?;
    catalog.automatic = crate::automatic_advisor(catalog.ids.clone()).map(|choice| choice.model);
    if action == "login" && catalog.ids.is_empty() {
        return Err("No ChatGPT guidance models available.".into());
    }
    Ok(catalog)
}

pub(crate) async fn models(root: &Path) -> Result<Vec<String>> {
    Ok(catalog(root, "status").await?.ids)
}

#[tauri::command]
pub(crate) async fn chatgpt_guidance(
    app: tauri::State<'_, App>,
    action: String,
) -> Result<Catalog> {
    if !matches!(action.as_str(), "status" | "login" | "logout") {
        return Err("Invalid sign-in action".into());
    }
    catalog(&app.root, &action).await
}

pub(crate) async fn advise(
    root: &Path,
    model: &str,
    instructions: &str,
    context: Value,
) -> Option<String> {
    let answer = bridge(
        root,
        json!({"action":"advise","model":model,"instructions":instructions,"context":context}),
        36,
    )
    .await
    .ok()?;
    let text = crate::memory::clean(answer.as_str()?, 900);
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the installed Pi Node runtime"]
    fn isolated_chatgpt_session_starts_signed_out() -> Result<()> {
        tauri::async_runtime::block_on(async {
            let root = tempfile::tempdir().map_err(crate::err)?;
            for action in ["status", "logout", "status"] {
                assert_eq!(
                    bridge(root.path(), json!({"action":action}), 12).await?,
                    json!({"ids":[],"refreshed":false})
                );
            }
            Ok(())
        })
    }
}
