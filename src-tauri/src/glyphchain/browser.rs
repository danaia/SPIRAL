use regex::Regex;

pub(super) struct BrowserCheck {
    fps: Option<u32>,
    seconds: u32,
    resolution: Option<String>,
    benchmark: bool,
}

impl BrowserCheck {
    pub(super) fn for_task(brief: &str) -> Option<Self> {
        let text = brief.to_lowercase();
        if !Regex::new(
            r"\b(three\.?js|webgpu|webgl2?|babylon\.?js|browser game|html5 canvas|canvas game)\b",
        )
        .unwrap()
        .is_match(&text)
        {
            return None;
        }
        let number = |pattern| {
            Regex::new(pattern)
                .unwrap()
                .captures(&text)
                .and_then(|c| c[1].parse::<u32>().ok())
        };
        let fps = number(r"\b(\d+)\+?\s*fps\b");
        let benchmark = fps.is_some() || text.contains("benchmark") || text.contains("frame time");
        let seconds =
            number(r"\b(\d+)[ -]*(?:s|sec|seconds?)\b[ *-]*(?:benchmark|performance test)")
                .or_else(|| number(r"\bbenchmark[^.\n\d]{0,40}(\d+)[ -]*(?:s|sec|seconds?)\b"))
                .or_else(|| number(r"\b(\d+)[ -]*(?:s|sec|seconds?)\b"))
                .unwrap_or(1)
                .max(1);
        let resolution = Regex::new(r"\b(\d{3,5})\s*[x×]\s*(\d{3,5})\b")
            .unwrap()
            .captures(&text)
            .map(|c| format!("{}x{}", &c[1], &c[2]));
        Some(Self {
            fps,
            seconds,
            resolution,
            benchmark,
        })
    }

    pub(super) fn instructions(&self) -> String {
        let mut note = String::from("Run a browser test (node verify.mjs or Playwright). Check actual nonblank rendered pixels, interaction and browser errors. Fail on errors. End successful test output with SPIRAL_RENDER <backend> <width>x<height> using measured values. A build or HTTP response alone cannot pass.");
        if self.benchmark {
            note.push_str(&format!(" Append three space-separated numbers on that same line: measured duration in seconds (at least {}), average FPS (at least {}), p95 frame time in ms. Resolution: {}. Use a sufficient bash timeout. Never simulate metrics.", self.seconds, self.fps.unwrap_or(1), self.resolution.as_deref().unwrap_or("actual viewport")));
        }
        note
    }

    pub(super) fn accepts(&self, output: &str, elapsed_ms: u64) -> bool {
        let Some((_, line)) = output
            .rsplit_once(" SPIRAL_RENDER ")
            .or_else(|| output.strip_prefix("SPIRAL_RENDER ").map(|s| ("", s)))
        else {
            return false;
        };
        let mut parts = line.split_whitespace();
        let Some(backend) = parts.next() else {
            return false;
        };
        if !matches!(
            backend.to_ascii_lowercase().as_str(),
            "webgpu" | "webgl" | "webgl2" | "canvas" | "canvas2d"
        ) {
            return false;
        }
        let Some(size) = parts.next() else {
            return false;
        };
        if !Regex::new(r"^[1-9]\d{1,4}x[1-9]\d{1,4}$")
            .unwrap()
            .is_match(size)
            || self.resolution.as_ref().is_some_and(|s| s != size)
        {
            return false;
        }
        if !self.benchmark {
            return true;
        }
        let mut metric = || {
            parts
                .next()
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|n| n.is_finite() && *n > 0.)
                .unwrap_or_default()
        };
        let (seconds, fps, p95) = (metric(), metric(), metric());
        seconds >= self.seconds as f64
            && seconds * 1000. <= elapsed_ms as f64 + 100.
            && fps >= self.fps.unwrap_or(1) as f64
            && p95 > 0.
    }
}

#[test]
fn browser_proof_requires_real_time_and_requested_metrics() {
    assert!(BrowserCheck::for_task("build a CLI").is_none());
    let gate = BrowserCheck::for_task(
        "Three.js WebGPU 100+ FPS 1920 × 1080. Fly for 20 seconds. 60-second benchmark",
    )
    .unwrap();
    let proof = "node verify.mjs SPIRAL_RENDER WebGPU 1920x1080 60 110 10.5";
    assert!(gate.accepts(proof, 61000));
    assert!(!gate.accepts(proof, 1000));
    assert!(!gate.accepts(&proof.replace(" 60 ", " 20 "), 61000));
    assert!(!gate.accepts("All checks passed", 61000));
    for bad in ["90", "NaN", "inf"] {
        assert!(!gate.accepts(&proof.replace("110", bad), 61000));
    }
    assert!(!gate.accepts(&proof.replace("1920", "1280"), 61000));
}
