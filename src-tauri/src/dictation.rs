mod whisper;
pub(crate) use whisper::Model as WhisperModel;

use crate::{App, Result};
use reqwest::{multipart, StatusCode};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::PathBuf,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tauri::ipc::Channel;
use tokio::{
    io::AsyncReadExt,
    process::Command,
    sync::{mpsc, Mutex},
    time::{timeout, Instant},
};

const SAMPLE_RATE: u32 = 16_000;
const FRAME_BYTES: usize = 1_280; // 40 ms of mono 16-bit PCM.
const FIRST_FRAME_BYTES: usize = FRAME_BYTES / 4;
const WAVEFORM_BINS: usize = 20;
const MAX_SECONDS: u64 = 180;
const MAX_BYTES: usize = SAMPLE_RATE as usize * 2 * MAX_SECONDS as usize;
const IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub(super) struct Dictation {
    session: Mutex<Option<(u32, mpsc::Sender<Control>)>>,
    openai_key: Mutex<Option<String>>,
    download: Mutex<()>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum DictationProvider {
    Local,
    Openai,
}

#[derive(Serialize)]
pub(super) struct DictationOptions {
    whisper_models: Vec<whisper::ModelOption>,
    openai_ready: bool,
}

#[tauri::command]
pub(super) async fn dictation_options(app: tauri::State<'_, App>) -> Result<DictationOptions> {
    let root = app.root.clone();
    let whisper_models = tokio::task::spawn_blocking(move || whisper::Model::options(&root))
        .await
        .map_err(crate::err)?;
    Ok(DictationOptions {
        whisper_models,
        openai_ready: project_key(&app).await.is_ok(),
    })
}

#[tauri::command]
pub(super) async fn download_whisper(
    app: tauri::State<'_, App>,
    model: whisper::Model,
    progress: Channel<whisper::DownloadProgress>,
) -> Result<()> {
    let _download = app
        .dictation
        .download
        .try_lock()
        .map_err(|_| "A Whisper model download is already in progress.")?;
    let path = model.path(&app.root);
    let check_path = path.clone();
    if tokio::task::spawn_blocking(move || whisper::ready(model, &check_path))
        .await
        .map_err(crate::err)?
    {
        return Ok(());
    }
    whisper::download(model, &path, &progress).await
}

#[tauri::command]
pub(super) async fn set_dictation_openai_key(
    app: tauri::State<'_, App>,
    api_key: String,
) -> Result<()> {
    let key = api_key.trim();
    if key.is_empty() {
        return project_key(&app).await.map(|_| ());
    }
    if !key.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err("Enter a valid OpenAI project API key.".into());
    }
    *app.dictation.openai_key.lock().await = Some(key.to_owned());
    Ok(())
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Control {
    Transcribe,
    Cancel,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Event {
    Opening,
    Waveform {
        elapsed_ms: usize,
        peaks: Vec<[i16; 2]>,
    },
    LimitReached,
    Transcribing,
    Failed {
        message: String,
    },
}

#[tauri::command]
pub(super) async fn control_dictation(
    app: tauri::State<'_, App>,
    id: u32,
    control: Control,
) -> Result<()> {
    let session = app.dictation.session.lock().await;
    if let Some((_, sender)) = session.as_ref().filter(|(active_id, _)| *active_id == id) {
        sender.try_send(control).map_err(|error| match error {
            mpsc::error::TrySendError::Closed(_) => "Dictation has ended.".to_owned(),
            mpsc::error::TrySendError::Full(_) => {
                "Dictation is still processing a command.".to_owned()
            }
        })?;
    }
    Ok(())
}

#[tauri::command]
pub(super) async fn start_dictation(
    app: tauri::State<'_, App>,
    id: u32,
    provider: DictationProvider,
    model: Option<whisper::Model>,
    events: Channel<Event>,
) -> Result<Option<String>> {
    if matches!(provider, DictationProvider::Openai) {
        project_key(&app).await?;
    }
    let (sender, mut controls) = mpsc::channel(4);
    {
        let mut session = app.dictation.session.lock().await;
        if session.is_some() {
            return Err("Dictation is already in progress.".into());
        }
        *session = Some((id, sender));
    }

    let result = dictate(
        &app,
        provider,
        model.unwrap_or_default(),
        &events,
        &mut controls,
    )
    .await;
    *app.dictation.session.lock().await = None;
    result
}

async fn project_key(app: &App) -> Result<String> {
    if let Some(key) = app.dictation.openai_key.lock().await.as_ref() {
        return Ok(key.clone());
    }
    app.openai
        .lock()
        .await
        .as_ref()
        .map(|profile| profile.key.clone())
        .or_else(|| std::env::var("OPENAI_API_KEY").ok())
        .filter(|key| !key.trim().is_empty() && key.trim().bytes().all(|b| b.is_ascii_graphic()))
        .ok_or_else(|| "Enter an OpenAI project key in Dictation settings.".into())
}

async fn dictate(
    app: &App,
    provider: DictationProvider,
    model: whisper::Model,
    events: &Channel<Event>,
    controls: &mut mpsc::Receiver<Control>,
) -> Result<Option<String>> {
    let Some(pcm) = record(events, controls).await? else {
        return Ok(None);
    };
    if pcm.len() < FRAME_BYTES * 5 {
        return Err("The recording was too short. Try speaking for at least a second.".into());
    }
    if !pcm
        .chunks_exact(2)
        .any(|sample| i16::from_le_bytes([sample[0], sample[1]]).unsigned_abs() >= 64)
    {
        return Err(
            "The microphone picked up no sound. Check your system input and try again.".into(),
        );
    }

    let pcm: Arc<[u8]> = pcm.into();
    loop {
        send(events, Event::Transcribing)?;
        let result = match provider {
            DictationProvider::Local => {
                transcribe_locally(model, model.path(&app.root), pcm.clone(), controls).await
            }
            DictationProvider::Openai => {
                let key = project_key(app).await?;
                tokio::select! {
                    biased;
                    _ = wait_to_cancel(controls) => return Ok(None),
                    result = transcribe_openai(key.trim(), encode_wav(&pcm)) => result.map(Some),
                }
            }
        };
        match result {
            Ok(text) => return Ok(text),
            Err(message) => {
                send(events, Event::Failed { message })?;
                if !wait_to_transcribe(controls).await? {
                    return Ok(None);
                }
            }
        }
    }
}

async fn transcribe_locally(
    model: whisper::Model,
    path: PathBuf,
    pcm: Arc<[u8]>,
    controls: &mut mpsc::Receiver<Control>,
) -> Result<Option<String>> {
    let canceled = Arc::new(AtomicBool::new(false));
    let flag = canceled.clone();
    let mut task =
        tokio::task::spawn_blocking(move || whisper::transcribe(model, &path, &pcm, &flag));
    tokio::select! {
        biased;
        _ = wait_to_cancel(controls) => {
            canceled.store(true, Ordering::Relaxed);
            let _ = task.await;
            Ok(None)
        }
        result = &mut task => result.map_err(crate::err)?.map(Some),
    }
}

#[cfg(target_os = "macos")]
pub(super) fn record_macos_microphone() -> ! {
    unsafe extern "C" {
        fn spiral_record_microphone(sample_rate: u32) -> !;
    }

    // The native recorder owns this subprocess and writes only PCM to stdout.
    unsafe { spiral_record_microphone(SAMPLE_RATE) }
}

#[cfg(target_os = "macos")]
fn microphone_command() -> io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("--record-microphone").stderr(Stdio::piped());
    Ok(command)
}

#[cfg(not(target_os = "macos"))]
fn microphone_command() -> io::Result<Command> {
    let mut command = Command::new("pw-record");
    command
        .args([
            // stdout otherwise carries an AU header and big-endian samples.
            // Waveform, Whisper and WAV encoding all consume headerless PCM.
            "--raw",
            "--rate",
            "16000",
            "--channels",
            "1",
            "--format",
            "s16",
            "--latency",
            "30ms",
            "--media-role",
            "Communication",
            "-",
        ])
        .stderr(Stdio::piped());
    Ok(command)
}

async fn record(
    events: &Channel<Event>,
    controls: &mut mpsc::Receiver<Control>,
) -> Result<Option<Vec<u8>>> {
    send(events, Event::Opening)?;
    let mut child = microphone_command()
        .and_then(|mut command| {
            command
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
        })
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound if cfg!(not(target_os = "macos")) => {
                "Install PipeWire’s pw-record utility to use dictation.".into()
            }
            _ => format!("Could not open the microphone: {error}"),
        })?;
    let mut input = child
        .stdout
        .take()
        .ok_or("Could not read from the microphone.")?;
    let mut pcm = Vec::new();
    let mut frame = [0; FRAME_BYTES];
    let end = Instant::now() + Duration::from_secs(MAX_SECONDS);
    let outcome = loop {
        let opening = cfg!(target_os = "macos") && pcm.is_empty();
        let frame_timeout = if opening {
            // macOS can ask for microphone access before the first audio frame.
            Duration::from_secs(60)
        } else {
            Duration::from_secs(4)
        };
        let frame_len = if opening {
            FIRST_FRAME_BYTES
        } else {
            FRAME_BYTES
        };
        let frame = &mut frame[..frame_len.min(MAX_BYTES - pcm.len())];
        tokio::select! {
            biased;
            control = controls.recv() => match control {
                Some(Control::Transcribe) => break Ok(Some(false)),
                _ => break Ok(None),
            },
            _ = tokio::time::sleep_until(end) => break Ok(Some(true)),
            read = timeout(frame_timeout, input.read_exact(frame)) => {
                if !matches!(read, Ok(Ok(_))) {
                    if let (Ok(Err(_)), Some(mut stderr)) = (read, child.stderr.take()) {
                        let mut message = String::new();
                        let result = timeout(Duration::from_millis(500), stderr.read_to_string(&mut message)).await;
                        if matches!(result, Ok(Ok(_))) && !message.trim().is_empty() {
                            break Err(message.trim().to_owned());
                        }
                    }
                    break Err("The microphone stopped sending audio. Check the default input in Sound settings and try again.".to_owned());
                }
                pcm.extend_from_slice(frame);
                if let Err(error) = send(events, Event::Waveform {
                    elapsed_ms: pcm.len() * 1000 / (SAMPLE_RATE as usize * 2),
                    peaks: waveform(frame),
                }) {
                    break Err(error);
                }
                if pcm.len() >= MAX_BYTES {
                    break Ok(Some(true));
                }
            }
        }
    };
    let _ = child.kill().await;
    let Some(reached_limit) = outcome? else {
        return Ok(None);
    };
    if reached_limit {
        send(events, Event::LimitReached)?;
        if !wait_to_transcribe(controls).await? {
            return Ok(None);
        }
    }
    Ok(Some(pcm))
}

fn send(events: &Channel<Event>, event: Event) -> Result<()> {
    events
        .send(event)
        .map_err(|_| "The dictation panel closed.".into())
}

async fn wait_to_transcribe(controls: &mut mpsc::Receiver<Control>) -> Result<bool> {
    timeout(IDLE_TIMEOUT, controls.recv())
        .await
        .map(|control| control == Some(Control::Transcribe))
        .map_err(|_| "The recording expired. Start a new dictation.".into())
}

async fn wait_to_cancel(controls: &mut mpsc::Receiver<Control>) {
    while controls.recv().await == Some(Control::Transcribe) {}
}

fn waveform(frame: &[u8]) -> Vec<[i16; 2]> {
    frame
        .chunks_exact(frame.len() / WAVEFORM_BINS)
        .map(|bin| {
            bin.chunks_exact(2).fold([0, 0], |[low, high], sample| {
                let value = i16::from_le_bytes([sample[0], sample[1]]);
                [low.min(value), high.max(value)]
            })
        })
        .collect()
}

fn encode_wav(pcm: &[u8]) -> Vec<u8> {
    let size = pcm.len() as u32;
    let mut wav = Vec::with_capacity(pcm.len() + 44);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(size + 36).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    wav.extend_from_slice(b"\x02\0\x10\0data");
    wav.extend_from_slice(&size.to_le_bytes());
    wav.extend_from_slice(pcm);
    wav
}

async fn transcribe_openai(key: &str, wav: Vec<u8>) -> Result<String> {
    const URL: &str = "https://api.openai.com/v1/audio/transcriptions";
    let audio = multipart::Part::bytes(wav)
        .file_name("dictation.wav")
        .mime_str("audio/wav")
        .map_err(crate::err)?;
    let form = multipart::Form::new()
        .text("model", "gpt-transcribe")
        .part("file", audio);
    let response = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(crate::err)?
        .post(URL)
        .bearer_auth(key)
        .multipart(form)
        .send()
        .await
        .map_err(transcription_error)?;
    match response.status() {
        status if status.is_success() => {}
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            return Err("OpenAI denied access. Enter a project key with transcription access in Dictation settings.".into());
        }
        StatusCode::TOO_MANY_REQUESTS => {
            return Err("OpenAI’s rate or usage limit was reached. Check your project limits before retrying.".into());
        }
        status => {
            return Err(format!(
                "OpenAI transcription failed (HTTP {}).",
                status.as_u16()
            ))
        }
    }
    #[derive(Deserialize)]
    struct Transcript {
        text: String,
    }
    let transcript = response
        .json::<Transcript>()
        .await
        .map_err(transcription_error)?;
    let text = transcript.text.trim();
    if text.is_empty() {
        return Err(
            "OpenAI returned an empty transcript. Try speaking closer to the microphone.".into(),
        );
    }
    Ok(text.to_owned())
}

fn transcription_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "OpenAI transcription timed out. You can retry this recording.".into()
    } else if error.is_decode() {
        "OpenAI returned an unreadable transcript.".into()
    } else {
        "Could not reach OpenAI transcription. Check your connection and retry.".into()
    }
}

pub(crate) async fn video_transcript(
    root: &std::path::Path,
    model: whisper::Model,
    pcm: Vec<u8>,
) -> Result<String> {
    let path = model.path(root);
    tokio::task::spawn_blocking(move || {
        whisper::transcribe(
            model,
            &path,
            &pcm,
            &std::sync::atomic::AtomicBool::new(false),
        )
    })
    .await
    .map_err(crate::err)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn pipewire_streams_raw_mono_pcm_for_whisper() {
        let command = microphone_command().unwrap();
        let args: Vec<_> = command
            .as_std()
            .get_args()
            .map(|s| s.to_str().unwrap())
            .collect();
        assert!(args.contains(&"--raw"));
        assert!(args.windows(2).any(|pair| pair == ["--rate", "16000"]));
        assert!(args.windows(2).any(|pair| pair == ["--channels", "1"]));
        assert!(args.windows(2).any(|pair| pair == ["--format", "s16"]));
        assert_eq!(args.last(), Some(&"-"));
    }

    #[test]
    fn encodes_microphone_pcm_as_mono_wav() {
        let pcm = [0, 128, 255, 127];
        let wav = encode_wav(&pcm);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()), 40);
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(&wav[20..24], &[1, 0, 1, 0]);
        assert_eq!(&wav[24..28], &16_000_u32.to_le_bytes());
        assert_eq!(&wav[28..32], &32_000_u32.to_le_bytes());
        assert_eq!(&wav[32..36], &[2, 0, 16, 0]);
        assert_eq!(&wav[36..44], b"data\x04\0\0\0");
        assert_eq!(&wav[44..], pcm);
    }

    #[test]
    fn waveform_reports_signed_peaks_in_their_time_bins() {
        for bytes in [
            FIRST_FRAME_BYTES,
            FRAME_BYTES,
            FRAME_BYTES - FIRST_FRAME_BYTES,
        ] {
            let mut frame = vec![0; bytes];
            frame[..2].copy_from_slice(&i16::MIN.to_le_bytes());
            frame[bytes - 2..].copy_from_slice(&i16::MAX.to_le_bytes());
            let peaks = waveform(&frame);
            assert_eq!(peaks.len(), 20);
            assert_eq!(peaks[0], [i16::MIN, 0]);
            assert_eq!(peaks[1..19], [[0, 0]; 18]);
            assert_eq!(peaks[19], [0, i16::MAX]);
        }
    }
}
