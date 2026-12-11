use crate::{err, private_dir, Result};
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    fs,
    io::{self, Read},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tauri::ipc::Channel;
use tokio::io::AsyncWriteExt;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

const MODEL_REPOSITORY: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1";
const MODEL_INVALID: &str =
    "The selected Whisper model is missing or damaged. Download it again in Dictation settings.";

#[derive(Clone, Copy, Default, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Model {
    #[default]
    TinyEnglish,
    BaseEnglish,
}

struct ModelFile {
    name: &'static str,
    bytes: u64,
    sha256: &'static str,
}

#[derive(serde::Serialize)]
pub(super) struct ModelOption {
    id: Model,
    name: &'static str,
    details: &'static str,
    bytes: u64,
    ready: bool,
}

impl Model {
    const ALL: [Self; 2] = [Self::TinyEnglish, Self::BaseEnglish];

    fn file(self) -> ModelFile {
        match self {
            Self::TinyEnglish => ModelFile {
                name: "ggml-tiny.en-q5_1.bin",
                bytes: 32_166_155,
                sha256: "c77c5766f1cef09b6b7d47f21b546cbddd4157886b3b5d6d4f709e91e66c7c2b",
            },
            Self::BaseEnglish => ModelFile {
                name: "ggml-base.en-q5_1.bin",
                bytes: 59_721_011,
                sha256: "4baf70dd0d7c4247ba2b81fafd9c01005ac77c2f9ef064e00dcf195d0e2fdd2f",
            },
        }
    }

    pub(super) fn path(self, root: &Path) -> PathBuf {
        root.join("dictation-models").join(self.file().name)
    }

    pub(super) fn options(root: &Path) -> Vec<ModelOption> {
        Self::ALL
            .into_iter()
            .map(|id| {
                let (name, details) = match id {
                    Self::TinyEnglish => (
                        "Whisper Tiny English",
                        "Fastest option for English dictation.",
                    ),
                    Self::BaseEnglish => (
                        "Whisper Base English",
                        "Higher accuracy for English dictation.",
                    ),
                };
                ModelOption {
                    id,
                    name,
                    details,
                    bytes: id.file().bytes,
                    ready: ready(id, &id.path(root)),
                }
            })
            .collect()
    }
}

fn open_model(path: &Path, file_spec: &ModelFile) -> Result<fs::File> {
    let dir = path.parent().expect("Whisper model has a data directory");
    let directory = fs::symlink_metadata(dir).map_err(|_| MODEL_INVALID)?;
    let file = fs::symlink_metadata(path).map_err(|_| MODEL_INVALID)?;
    if !directory.is_dir()
        || directory.permissions().mode() & 0o077 != 0
        || !file.is_file()
        || file.permissions().mode() & 0o077 != 0
        || file.len() != file_spec.bytes
    {
        return Err(MODEL_INVALID.into());
    }
    fs::File::open(path).map_err(|_| MODEL_INVALID.into())
}

fn matches_model(file: &ModelFile, hash: Sha256, bytes: u64) -> bool {
    bytes == file.bytes && format!("{:x}", hash.finalize()) == file.sha256
}

pub(super) fn ready(model: Model, path: &Path) -> bool {
    let file_spec = model.file();
    let Ok(file) = open_model(path, &file_spec) else {
        return false;
    };
    let mut hash = Sha256::new();
    io::copy(&mut file.take(file_spec.bytes + 1), &mut hash)
        .is_ok_and(|bytes| matches_model(&file_spec, hash, bytes))
}

#[derive(Clone, serde::Serialize)]
pub(crate) struct DownloadProgress {
    downloaded: u64,
    total: u64,
}

pub(super) async fn download(
    model: Model,
    path: &Path,
    progress: &Channel<DownloadProgress>,
) -> Result<()> {
    let file_spec = model.file();
    let dir = path.parent().expect("Whisper model has a data directory");
    private_dir(dir)?;
    let directory = fs::symlink_metadata(dir).map_err(err)?;
    if !directory.is_dir() || directory.permissions().mode() & 0o077 != 0 {
        return Err("SPIRAL needs a private dictation-models directory in its app data.".into());
    }

    let mut response = reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(30 * 60))
        .build()
        .map_err(err)?
        .get(format!(
            "{MODEL_REPOSITORY}/{}?download=true",
            file_spec.name
        ))
        .send()
        .await
        .map_err(download_error)?
        .error_for_status()
        .map_err(download_error)?;
    if response
        .content_length()
        .is_some_and(|size| size != file_spec.bytes)
    {
        return Err("The Whisper download has an unexpected size. Please try again.".into());
    }

    let (file, temporary) = tempfile::Builder::new()
        .prefix("whisper-download-")
        .tempfile_in(dir)
        .map_err(err)?
        .into_parts();
    let mut file = tokio::fs::File::from_std(file);
    let mut hash = Sha256::new();
    let mut downloaded = 0;
    let mut last_percent = 0;
    while let Some(chunk) = response.chunk().await.map_err(download_error)? {
        downloaded += chunk.len() as u64;
        if downloaded > file_spec.bytes {
            return Err("The Whisper download has an unexpected size. Please try again.".into());
        }
        file.write_all(&chunk).await.map_err(err)?;
        hash.update(&chunk);
        let percent = downloaded * 100 / file_spec.bytes;
        if percent > last_percent {
            last_percent = percent;
            let _ = progress.send(DownloadProgress {
                downloaded,
                total: file_spec.bytes,
            });
        }
    }
    if !matches_model(&file_spec, hash, downloaded) {
        return Err("The Whisper download failed its integrity check. Please try again.".into());
    }
    file.sync_all().await.map_err(err)?;
    drop(file);
    temporary.persist(path).map_err(err)
}

fn download_error(error: reqwest::Error) -> String {
    if let Some(status) = error.status() {
        return format!(
            "The Whisper model server returned HTTP {}. Please try again.",
            status.as_u16()
        );
    }
    "Could not download the Whisper model. Check your connection and try again.".into()
}

pub(super) fn transcribe(
    model: Model,
    path: &Path,
    pcm: &[u8],
    canceled: &AtomicBool,
) -> Result<String> {
    let file_spec = model.file();
    let mut bytes = Vec::with_capacity(file_spec.bytes as usize);
    open_model(path, &file_spec)?
        .take(file_spec.bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    let mut hash = Sha256::new();
    hash.update(&bytes);
    if !matches_model(&file_spec, hash, bytes.len() as u64) {
        return Err(MODEL_INVALID.into());
    }
    if canceled.load(Ordering::Relaxed) {
        return Ok(String::new());
    }

    let mut context_params = WhisperContextParameters::default();
    context_params.use_gpu = false;
    let context = WhisperContext::new_from_buffer_with_params(&bytes, context_params)
        .map_err(|error| format!("Could not load the Whisper model: {error}"))?;
    drop(bytes);
    let mut state = context.create_state().map_err(err)?;
    let samples: Vec<f32> = pcm
        .chunks_exact(2)
        .map(|sample| f32::from(i16::from_le_bytes([sample[0], sample[1]])) / 32768.0)
        .collect();
    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    let threads = std::thread::available_parallelism().map_or(1, |count| count.get().min(8));
    params.set_n_threads(threads as i32);
    params.set_language(Some("en"));
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    // The flag remains alive throughout the synchronous call and the callback only reads it.
    unsafe {
        params.set_abort_callback(Some(abort));
        params.set_abort_callback_user_data(std::ptr::from_ref(canceled).cast_mut().cast());
    }
    state
        .full(params, &samples)
        .map_err(|error| format!("Whisper could not transcribe this recording: {error}"))?;
    let mut text = String::new();
    for segment in state.as_iter() {
        text.push_str(&segment.to_str_lossy().map_err(err)?);
    }
    let text = text.trim();
    if text.is_empty() {
        return Err("Whisper didn’t detect speech. Try speaking closer to the microphone.".into());
    }
    Ok(text.to_owned())
}

unsafe extern "C" fn abort(data: *mut c_void) -> bool {
    // The caller installs a pointer to a live AtomicBool for the duration of inference.
    unsafe { (*data.cast::<AtomicBool>()).load(Ordering::Relaxed) }
}
