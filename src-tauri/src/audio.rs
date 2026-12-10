use std::{
    f32::consts::TAU,
    io::Write,
    process::{Command, Stdio},
};

#[tauri::command]
pub(super) fn play_chime(event: String) {
    let notes: &[f32] = match event.as_str() {
        "start" => &[440.0, 587.33],
        "stop" => &[587.33, 440.0],
        "complete" => &[523.25, 659.25, 783.99],
        _ => return,
    };
    tauri::async_runtime::spawn_blocking(move || {
        const RATE: usize = 24_000;
        let samples = (notes.len() - 1) * (RATE / 10) + RATE * 27 / 100;
        let mut pcm = Vec::with_capacity(samples * 2);
        for sample in 0..samples {
            let mut amplitude = 0.0;
            for (index, frequency) in notes.iter().enumerate() {
                let Some(offset) = sample.checked_sub(index * (RATE / 10)) else {
                    continue;
                };
                let time = offset as f32 / RATE as f32;
                if time < 0.27 {
                    let envelope = (time / 0.02).min(1.0) * (-15.0 * (time - 0.02).max(0.0)).exp();
                    amplitude += (TAU * frequency * time).sin() * envelope * 0.045;
                }
            }
            pcm.extend_from_slice(&((amplitude * i16::MAX as f32) as i16).to_le_bytes());
        }

        if let Ok(mut player) = Command::new("pw-play")
            .args([
                "--raw",
                "--rate",
                "24000",
                "--channels",
                "1",
                "--format",
                "s16",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut input) = player.stdin.take() {
                let _ = input.write_all(&pcm);
            }
            let _ = player.wait();
        }
    });
}
