use crate::commands::{
    configured_ffmpeg_path_for_transcription, subtitle_generation_video_source,
    transcription_media_asset_source,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use tauri::Emitter;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;
const MAX_PROCESS_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct WhisperComponentValidation {
    pub kind: String,
    pub path: String,
    pub valid: bool,
    pub version: Option<String>,
    #[serde(rename = "sizeBytes")]
    pub size_bytes: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WhisperConfigurationStatus {
    pub engine: WhisperComponentValidation,
    #[serde(rename = "smallModel")]
    pub small_model: WhisperComponentValidation,
    #[serde(rename = "mediumModel")]
    pub medium_model: WhisperComponentValidation,
    #[serde(rename = "ffmpegReady")]
    pub ffmpeg_ready: bool,
    pub ready: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SubtitleGenerationOptions {
    pub language: String,
    pub model: String,
    #[serde(default, rename = "outputKind")]
    pub output_kind: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SubtitleGenerationStartResult {
    #[serde(rename = "taskId")]
    pub task_id: String,
}

#[derive(Debug, Clone, Serialize)]
struct SubtitleGenerationEvent {
    #[serde(rename = "taskId")]
    task_id: String,
    state: String,
    progress: f64,
    #[serde(rename = "elapsedSeconds")]
    elapsed_seconds: f64,
    error: Option<String>,
    #[serde(rename = "vttContent")]
    vtt_content: Option<String>,
    #[serde(rename = "textContent")]
    text_content: Option<String>,
    #[serde(rename = "suggestedFileName")]
    suggested_file_name: Option<String>,
    #[serde(rename = "detectedLanguage", skip_serializing_if = "Option::is_none")]
    detected_language: Option<String>,
}

#[derive(Debug, Clone)]
struct SubtitleGenerationTask {
    project_path: String,
    block_id: String,
    cancel: Arc<AtomicBool>,
}

static SUBTITLE_GENERATION_TASKS: OnceLock<Mutex<HashMap<String, SubtitleGenerationTask>>> =
    OnceLock::new();

fn subtitle_generation_tasks() -> &'static Mutex<HashMap<String, SubtitleGenerationTask>> {
    SUBTITLE_GENERATION_TASKS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn empty_validation(kind: &str, path: &str) -> WhisperComponentValidation {
    WhisperComponentValidation {
        kind: kind.to_string(),
        path: path.to_string(),
        valid: false,
        version: None,
        size_bytes: None,
        error: None,
    }
}

fn normalized_path(value: &str) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(path) = value.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{}", path));
        }
        if let Some(path) = value.strip_prefix(r"\\?\") {
            return PathBuf::from(path);
        }
    }
    PathBuf::from(value)
}

fn canonical_user_path(path: &Path) -> PathBuf {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    normalized_path(&canonical.to_string_lossy())
}

fn resolve_engine_path(raw_path: &str) -> PathBuf {
    let selected = normalized_path(raw_path);
    if selected.is_file() {
        return selected;
    }
    if selected.is_dir() {
        for relative_path in [
            PathBuf::from("whisper-cli.exe"),
            PathBuf::from("Release").join("whisper-cli.exe"),
            PathBuf::from("bin").join("whisper-cli.exe"),
        ] {
            let candidate = selected.join(relative_path);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    selected
}

fn read_limited<R: Read>(mut stream: R, max_bytes: u64) -> (Vec<u8>, bool) {
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 8192];
    let mut exceeded = false;
    loop {
        let read = match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(value) => value,
            Err(_) => break,
        };
        let remaining = max_bytes.saturating_sub(bytes.len() as u64) as usize;
        let retained = remaining.min(read);
        bytes.extend_from_slice(&buffer[..retained]);
        if retained < read {
            exceeded = true;
        }
    }
    (bytes, exceeded)
}

fn run_checked_command(
    mut command: Command,
    timeout: Duration,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    #[cfg(target_os = "windows")]
    command.creation_flags(CREATE_NO_WINDOW);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout_reader = thread::spawn(move || {
        stdout
            .map(|stream| read_limited(stream, MAX_PROCESS_OUTPUT_BYTES))
            .unwrap_or_default()
    });
    let stderr_reader = thread::spawn(move || {
        stderr
            .map(|stream| read_limited(stream, MAX_PROCESS_OUTPUT_BYTES))
            .unwrap_or_default()
    });
    let started_at = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started_at.elapsed() < timeout => thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Le composant n'a pas répondu dans le délai prévu".to_string());
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.to_string());
            }
        }
    };
    let (stdout, stdout_exceeded) = stdout_reader.join().unwrap_or_default();
    let (stderr, stderr_exceeded) = stderr_reader.join().unwrap_or_default();
    if stdout_exceeded || stderr_exceeded {
        return Err("La sortie du composant est anormalement volumineuse".to_string());
    }
    if !status.success() {
        let stderr_text = String::from_utf8_lossy(&stderr);
        let detail = stderr_text
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("Le composant a retourné une erreur");
        return Err(detail.chars().take(500).collect());
    }
    Ok((stdout, stderr))
}

fn validate_engine(raw_path: &str) -> WhisperComponentValidation {
    let mut validation = empty_validation("engine", raw_path.trim());
    if validation.path.is_empty() {
        validation.error = Some("Aucun moteur sélectionné".to_string());
        return validation;
    }
    let path = resolve_engine_path(&validation.path);
    if !path.is_absolute() || !path.is_file() {
        validation.error = Some("Le dossier sélectionné ne contient pas whisper-cli.exe à la racine, dans Release ou dans bin".to_string());
        return validation;
    }
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    if !file_name.eq_ignore_ascii_case("whisper-cli.exe") {
        validation.error = Some("Sélectionnez whisper-cli.exe".to_string());
        return validation;
    }
    validation.path = canonical_user_path(&path).to_string_lossy().to_string();
    let mut version_command = Command::new(&path);
    version_command.arg("--version");
    let output = run_checked_command(version_command, Duration::from_secs(20)).or_else(|_| {
        let mut help_command = Command::new(&path);
        help_command.arg("--help");
        run_checked_command(help_command, Duration::from_secs(20))
    });
    match output {
        Ok((stdout, stderr)) => {
            let stdout_text = String::from_utf8_lossy(&stdout);
            let stderr_text = String::from_utf8_lossy(&stderr);
            let version = stdout_text
                .lines()
                .chain(stderr_text.lines())
                .find(|line| !line.trim().is_empty())
                .map(|line| line.trim().chars().take(200).collect::<String>());
            validation.valid = true;
            validation.version = version;
        }
        Err(error) => validation.error = Some(format!("Impossible de vérifier Whisper : {error}")),
    }
    validation
}

fn validate_model(kind: &str, raw_path: &str) -> WhisperComponentValidation {
    let mut validation = empty_validation(kind, raw_path.trim());
    if validation.path.is_empty() {
        validation.error = Some("Aucun modèle sélectionné".to_string());
        return validation;
    }
    let path = normalized_path(&validation.path);
    if !path.is_absolute() || !path.is_file() {
        validation.error = Some("Le modèle sélectionné est introuvable".to_string());
        return validation;
    }
    if path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        != "bin"
    {
        validation.error = Some("Sélectionnez un modèle Whisper au format .bin".to_string());
        return validation;
    }
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let expected_family = if kind == "small" { "small" } else { "medium" };
    if !file_name.contains(expected_family) {
        validation.error = Some(format!("Sélectionnez un modèle {expected_family}"));
        return validation;
    }
    let size = match fs::metadata(&path) {
        Ok(metadata) => metadata.len(),
        Err(error) => {
            validation.error = Some(error.to_string());
            return validation;
        }
    };
    if size < 10 * 1024 * 1024 {
        validation.error = Some("Le fichier du modèle paraît incomplet".to_string());
        return validation;
    }
    validation.path = canonical_user_path(&path).to_string_lossy().to_string();
    validation.size_bytes = Some(size);
    validation.valid = true;
    validation
}

#[tauri::command]
pub fn validate_whisper_component_path(kind: String, path: String) -> WhisperComponentValidation {
    match kind.as_str() {
        "engine" => validate_engine(&path),
        "small" | "medium" => validate_model(&kind, &path),
        _ => {
            let mut validation = empty_validation(&kind, &path);
            validation.error = Some("Composant Whisper inconnu".to_string());
            validation
        }
    }
}

#[tauri::command]
pub fn inspect_whisper_configuration(
    whisper_cli_path: Option<String>,
    whisper_small_model_path: Option<String>,
    whisper_medium_model_path: Option<String>,
) -> WhisperConfigurationStatus {
    let engine = validate_engine(whisper_cli_path.as_deref().unwrap_or_default());
    let small_model = validate_model(
        "small",
        whisper_small_model_path.as_deref().unwrap_or_default(),
    );
    let medium_model = validate_model(
        "medium",
        whisper_medium_model_path.as_deref().unwrap_or_default(),
    );
    let ffmpeg_ready = configured_ffmpeg_path_for_transcription().is_ok();
    let ready = engine.valid && ffmpeg_ready && (small_model.valid || medium_model.valid);
    WhisperConfigurationStatus {
        engine,
        small_model,
        medium_model,
        ffmpeg_ready,
        ready,
    }
}

fn validate_language(value: &str) -> Result<String, String> {
    let normalized = value.trim().to_ascii_lowercase();
    const LANGUAGES: &[&str] = &[
        "auto", "fr", "en", "de", "es", "it", "pt", "nl", "pl", "tr", "ro", "cs", "da", "sv", "fi",
        "el", "hu", "bg", "hr", "et", "lt", "lv", "sk", "sl", "mt", "cy", "eu", "br",
    ];
    LANGUAGES
        .contains(&normalized.as_str())
        .then_some(normalized)
        .ok_or_else(|| "Langue de transcription non prise en charge".to_string())
}

fn emit_event(app: &tauri::AppHandle, event: SubtitleGenerationEvent) {
    let _ = app.emit("subtitle-generation-progress", event);
}

fn run_cancellable_process<F>(
    mut command: Command,
    cancel: Arc<AtomicBool>,
    mut on_tick: F,
) -> Result<(Vec<u8>, Vec<u8>), String>
where
    F: FnMut(),
{
    #[cfg(target_os = "windows")]
    command.creation_flags(CREATE_NO_WINDOW);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout_reader = thread::spawn(move || {
        stdout
            .map(|stream| read_limited(stream, MAX_PROCESS_OUTPUT_BYTES))
            .unwrap_or_default()
    });
    let stderr_reader = thread::spawn(move || {
        stderr
            .map(|stream| read_limited(stream, MAX_PROCESS_OUTPUT_BYTES))
            .unwrap_or_default()
    });
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_reader.join();
            let _ = stderr_reader.join();
            return Err("__CANCELLED__".to_string());
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                on_tick();
                thread::sleep(Duration::from_millis(250));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.to_string());
            }
        }
    };
    let (stdout, stdout_exceeded) = stdout_reader.join().unwrap_or_default();
    let (stderr, stderr_exceeded) = stderr_reader.join().unwrap_or_default();
    if stdout_exceeded || stderr_exceeded {
        return Err("La sortie du composant est anormalement volumineuse".to_string());
    }
    if !status.success() {
        let stderr_text = String::from_utf8_lossy(&stderr);
        let stdout_text = String::from_utf8_lossy(&stdout);
        let detail = stderr_text
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .or_else(|| {
                stdout_text
                    .lines()
                    .rev()
                    .find(|line| !line.trim().is_empty())
            })
            .unwrap_or("Le composant a retourné une erreur");
        return Err(detail.chars().take(500).collect());
    }
    Ok((stdout, stderr))
}

fn detected_whisper_language(stdout: &[u8], stderr: &[u8]) -> Option<String> {
    let output = format!(
        "{}\n{}",
        String::from_utf8_lossy(stdout),
        String::from_utf8_lossy(stderr)
    );
    let pattern = regex::Regex::new(
        r"(?i)(?:auto[- ]detected|detected)\s+language\s*:\s*([a-z]{2,3})(?:\s|\(|$)",
    )
    .expect("valid Whisper detected language regex");
    pattern
        .captures(&output)
        .and_then(|captures| captures.get(1))
        .map(|value| value.as_str().to_ascii_lowercase())
}

const SUBTITLE_MAX_LINE_CHARS: usize = 42;
const SUBTITLE_MAX_WORDS_PER_LINE: usize = 8;
const SUBTITLE_MAX_WORDS: usize = 14;
const SUBTITLE_TARGET_WORDS: usize = 9;

#[derive(Debug, Clone)]
struct RawSubtitleCue {
    start_ms: u64,
    end_ms: u64,
    text: String,
}

#[derive(Debug, Clone)]
struct TimedSubtitleWord {
    text: String,
    start_ms: u64,
    end_ms: u64,
    sound_event: bool,
}

#[cfg(test)]
fn parse_vtt_time(value: &str) -> Option<u64> {
    let normalized = value.trim().replace(',', ".");
    let mut parts = normalized.split(':').collect::<Vec<_>>();
    if parts.len() == 2 {
        parts.insert(0, "0");
    }
    if parts.len() != 3 {
        return None;
    }
    let hours = parts[0].parse::<u64>().ok()?;
    let minutes = parts[1].parse::<u64>().ok()?;
    let mut seconds_parts = parts[2].split('.');
    let seconds = seconds_parts.next()?.parse::<u64>().ok()?;
    let milliseconds_text = seconds_parts.next().unwrap_or("0");
    let milliseconds = format!("{milliseconds_text:0<3}")
        .chars()
        .take(3)
        .collect::<String>()
        .parse::<u64>()
        .ok()?;
    Some((((hours * 60) + minutes) * 60 + seconds) * 1000 + milliseconds)
}

fn format_vtt_time(value_ms: u64) -> String {
    let milliseconds = value_ms % 1000;
    let total_seconds = value_ms / 1000;
    let seconds = total_seconds % 60;
    let total_minutes = total_seconds / 60;
    let minutes = total_minutes % 60;
    let hours = total_minutes / 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{milliseconds:03}")
}

#[cfg(test)]
fn parse_vtt_cues(source: &str) -> Vec<RawSubtitleCue> {
    source
        .split("\n\n")
        .filter_map(|block| {
            let lines = block.lines().collect::<Vec<_>>();
            let timing_index = lines.iter().position(|line| line.contains("-->"))?;
            let mut timing = lines[timing_index].split("-->");
            let start_ms = parse_vtt_time(timing.next()?)?;
            let end_token = timing.next()?.split_whitespace().next()?;
            let end_ms = parse_vtt_time(end_token)?;
            if end_ms <= start_ms {
                return None;
            }
            let text = lines
                .iter()
                .skip(timing_index + 1)
                .map(|line| line.trim())
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            (!text.is_empty()).then_some(RawSubtitleCue {
                start_ms,
                end_ms,
                text,
            })
        })
        .collect()
}

fn normalized_word(value: &str) -> String {
    value
        .trim_matches(|character: char| {
            !character.is_alphanumeric() && character != '\'' && character != '’'
        })
        .to_lowercase()
}

fn timed_words(cues: &[RawSubtitleCue]) -> Vec<TimedSubtitleWord> {
    let mut words: Vec<TimedSubtitleWord> = Vec::new();
    for cue in cues {
        let text = cue.text.trim();
        if text.is_empty() {
            continue;
        }
        // The engine supplies word boundaries (-ml 1 -sow). Never invent
        // word timings by distributing a sentence over its duration.
        if let Some(event) = words.last_mut().filter(|word| {
            word.sound_event && word.text.starts_with('[') && !word.text.ends_with(']')
        }) {
            event.text.push(' ');
            event.text.push_str(text);
            event.end_ms = cue.end_ms;
            continue;
        }
        words.push(TimedSubtitleWord {
            text: text.to_string(),
            start_ms: cue.start_ms,
            end_ms: cue.end_ms,
            sound_event: text.starts_with('[') || matches!(text, "♪" | "♫" | "♬"),
        });
    }
    words
}

fn normalize_whisper_json(source: &str) -> Result<String, String> {
    let data: serde_json::Value = serde_json::from_str(source)
        .map_err(|error| format!("Horodatages Whisper invalides : {error}"))?;
    let mut cues = aligned_whisper_cues(&data)?;
    let duration = data.get("duration_ms").and_then(serde_json::Value::as_u64);
    // DTW supplies acoustic points, not display intervals. Keep their onsets,
    // with a short reading tail capped by the following onset and media end.
    for index in 0..cues.len() {
        let limit = cues.get(index + 1).map(|cue| cue.start_ms).or(duration).unwrap_or(u64::MAX);
        cues[index].end_ms = (cues[index].end_ms + 300).min(limit);
    }
    resegment_vtt(&cues, duration)
}

fn aligned_whisper_cues(data: &serde_json::Value) -> Result<Vec<RawSubtitleCue>, String> {
    let segments = data.get("transcription").and_then(serde_json::Value::as_array)
        .ok_or("Horodatages détaillés absents de la sortie Whisper")?;
    let mut cues = Vec::new();
    for segment in segments {
        let text = segment.get("text").and_then(serde_json::Value::as_str).unwrap_or("").trim();
        // Timestamp/special tokens and punctuation-only output do not describe
        // speech or a sound event. In particular, do not display trailing "...".
        if !text.chars().any(|c| c.is_alphanumeric() || matches!(c, '♪' | '♫' | '♬')) { continue; }
        // Non-verbal annotations are optional; never merge them into speech.
        if (text.starts_with('[') && text.ends_with(']'))
            || text.chars().all(|c| c.is_whitespace() || matches!(c, '♪' | '♫' | '♬')) { continue; }
        let (start_ms, end_ms) = segment_dtw_bounds(segment)?;
        cues.push(RawSubtitleCue { start_ms, end_ms, text: text.to_string() });
    }
    // Several words mapped to exactly the same instant have no usable acoustic
    // alignment. Do not turn such decoder output into an apparent utterance.
    // This is a timing validity check, never a blacklist of words or domains.
    let mut aligned = Vec::new();
    let mut index = 0;
    while index < cues.len() {
        let mut end = index + 1;
        if cues[index].start_ms == cues[index].end_ms {
            while end < cues.len() && cues[end].start_ms == cues[index].start_ms
                && cues[end].end_ms == cues[index].end_ms { end += 1; }
        }
        if end - index < 3 { aligned.extend_from_slice(&cues[index..end]); }
        index = end;
    }
    Ok(aligned)
}

fn segment_dtw_bounds(segment: &serde_json::Value) -> Result<(u64, u64), String> {
    let tokens = segment.get("tokens").and_then(serde_json::Value::as_array)
            .ok_or("Repères d'alignement DTW absents de la sortie Whisper")?;
        let anchors = tokens.iter().filter_map(|token| {
            let text = token.get("text")?.as_str()?;
            if text.starts_with("[_") || !text.chars().any(char::is_alphanumeric) { return None; }
            token.get("t_dtw")?.as_i64().filter(|time| *time >= 0)
                .map(|time| time as u64 * 10)
        }).collect::<Vec<_>>();
        // t_dtw is in centiseconds. offsets/from/to are a different, coarse
        // clock: using them here can put speech over the opening title/music.
        let start_ms = *anchors.first().ok_or("Repères d'alignement DTW invalides")?;
        let end_ms = *anchors.last().filter(|end| **end >= start_ms)
            .ok_or("Fin d'alignement DTW invalide")?;
    Ok((start_ms, end_ms))
}

#[derive(Debug)]
struct SubtitleWindow {
    from_ms: u64,
    to_ms: u64,
    keep_from_ms: u64,
    keep_to_ms: u64,
}

fn stitch_subtitle_window(merged: &mut Vec<serde_json::Value>, next: Vec<serde_json::Value>, boundary: u64) {
    if merged.is_empty() { merged.extend(next); return; }
    if next.is_empty() { return; }
    let label = |segment: &serde_json::Value| normalized_word(segment["text"].as_str().unwrap_or(""));
    let before = merged.iter().map(&label).collect::<Vec<_>>();
    let after = next.iter().map(&label).collect::<Vec<_>>();
    let mut best: Option<(u64, usize, usize)> = None;
    for (left, word) in before.iter().enumerate() {
        let left_time = segment_dtw_bounds(&merged[left]).unwrap().0;
        if left_time.abs_diff(boundary) > 5000 || word.is_empty() { continue; }
        for (right, candidate) in after.iter().enumerate() {
            let right_time = segment_dtw_bounds(&next[right]).unwrap().0;
            if word != candidate || left_time.abs_diff(right_time) > 1000 { continue; }
            let mut count = 0;
            while left + count < before.len() && right + count < after.len()
                && before[left + count] == after[right + count] { count += 1; }
            let unique_single = count == 1 && left_time.abs_diff(right_time) <= 500
                && before.iter().filter(|item| *item == word).count() == 1
                && after.iter().filter(|item| *item == word).count() == 1;
            if count < 2 && !unique_single { continue; }
            // Join on the same spoken word, rather than cutting independently
            // on two slightly different DTW clocks (which can lose a word).
            for offset in 0..count {
                let left_end = left + offset;
                let right_end = right + offset;
                let a = segment_dtw_bounds(&merged[left_end]).unwrap().0;
                let b = segment_dtw_bounds(&next[right_end]).unwrap().0;
                let score = a.abs_diff(boundary) + b.abs_diff(boundary) + a.abs_diff(b);
                if best.as_ref().map(|best| score < best.0).unwrap_or(true) {
                    best = Some((score, left_end, right_end));
                }
            }
        }
    }
    if let Some((_, left, right)) = best {
        merged.truncate(left + 1);
        merged.extend(next.into_iter().skip(right + 1));
    } else {
        // Silence or unrelated recognition in the overlap: retain the common
        // time partition, without inventing text from an expected transcript.
        merged.retain(|segment| segment_dtw_bounds(segment).unwrap().0 < boundary);
        merged.extend(next.into_iter().filter(|segment| segment_dtw_bounds(segment).unwrap().0 >= boundary));
    }
}

fn subtitle_windows(duration_ms: u64) -> Vec<SubtitleWindow> {
    let mut windows = Vec::new();
    let mut start = 0;
    while start < duration_ms {
        // Each window has its own decoder context. Five seconds on either
        // side protect words crossing the ownership boundary. Merge a short
        // tail into the last window rather than decoding silence in isolation.
        let end = if duration_ms - start <= 40_000 { duration_ms } else { start + 20_000 };
        windows.push(SubtitleWindow {
            from_ms: start.saturating_sub(5000),
            to_ms: (end + 5000).min(duration_ms),
            keep_from_ms: start,
            keep_to_ms: end,
        });
        start = end;
    }
    windows
}

fn pcm_wav_duration_ms(path: &Path) -> Result<u64, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut header = [0; 12];
    file.read_exact(&mut header).map_err(|e| e.to_string())?;
    if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
        return Err("Piste PCM WAV non reconnue".into());
    }
    let mut byte_rate = None;
    loop {
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk).map_err(|_| "Durée de la piste PCM introuvable".to_string())?;
        let size = u32::from_le_bytes(chunk[4..].try_into().unwrap()) as u64;
        let position = file.stream_position().map_err(|e| e.to_string())?;
        if &chunk[..4] == b"fmt " && size >= 16 {
            let mut format = [0; 16];
            file.read_exact(&mut format).map_err(|e| e.to_string())?;
            byte_rate = Some(u32::from_le_bytes(format[8..12].try_into().unwrap()) as u64);
        } else if &chunk[..4] == b"data" {
            let rate = byte_rate.filter(|rate| *rate > 0).ok_or("Débit PCM invalide")?;
            let available = file.metadata().map_err(|e| e.to_string())?.len().saturating_sub(position);
            return Ok(size.min(available).saturating_mul(1000) / rate);
        }
        file.seek(SeekFrom::Start(position + size + size % 2)).map_err(|e| e.to_string())?;
    }
}

fn run_windowed_subtitles<F: FnMut()>(
    engine: &Path, model: &Path, model_kind: &str, language: &str,
    audio: &Path, output: &Path, cancel: Arc<AtomicBool>, mut on_tick: F,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let duration = pcm_wav_duration_ms(audio)?;
    let mut merged = Vec::new();
    let mut languages: HashMap<String, usize> = HashMap::new();
    let mut diagnostics = Vec::new();
    for (index, window) in subtitle_windows(duration).iter().enumerate() {
        if cancel.load(Ordering::Relaxed) { return Err("__CANCELLED__".into()); }
        let base = output.with_file_name(format!("window-{index:04}"));
        let mut attempt = 0;
        loop {
            let context_end = (window.to_ms + attempt * 500).min(duration);
            let mut command = Command::new(engine);
            command.arg("-m").arg(model).arg("-f").arg(audio).arg("-l").arg(language)
                .arg("-ot").arg(window.from_ms.to_string())
                .arg("-d").arg((context_end - window.from_ms).to_string())
                .args(["-ojf", "-ml", "1", "-sow", "-nth", "0.6", "-lpt", "-1.0", "-dtw"])
                .arg(model_kind).arg("-nfa").arg("-of").arg(&base);
            match run_cancellable_process(command, cancel.clone(), &mut on_tick) {
                Ok(_) => break,
                // whisper.cpp can assert on a very short terminal DTW frame.
                // Retry with more acoustic context; keep the ownership clocks
                // unchanged and never fall back to coarse offsets.
                Err(error) if error.contains("filter_width") && attempt < 2
                    && context_end < duration => {
                    diagnostics.push(serde_json::json!({"window":index,"retry":attempt + 1,"reason":error}));
                    attempt += 1;
                }
                Err(error) => return Err(error),
            }
        }
        let data: serde_json::Value = serde_json::from_slice(&fs::read(base.with_extension("json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let cues = aligned_whisper_cues(&data)?;
        diagnostics.push(serde_json::json!({"window":index,"core_start_ms":window.keep_from_ms,
            "core_end_ms":window.keep_to_ms,"aligned_units":cues.len()}));
        let locale = data.pointer("/result/language").and_then(serde_json::Value::as_str).unwrap_or("und");
        *languages.entry(locale.to_string()).or_default() += cues.len();
        let mut next = Vec::new();
        for segment in data["transcription"].as_array().ok_or("Segments Whisper absents")? {
            let text = segment["text"].as_str().unwrap_or("").trim();
            let Ok((start, end)) = segment_dtw_bounds(segment) else { continue; };
            if !cues.iter().any(|cue| cue.text == text && cue.start_ms == start && cue.end_ms == end) { continue; }
            if start < duration { next.push(segment.clone()); }
        }
        stitch_subtitle_window(&mut merged, next, window.keep_from_ms);
    }
    merged.sort_by_key(|segment| segment_dtw_bounds(segment).map(|b| b.0).unwrap_or(u64::MAX));
    merged.dedup_by(|a, b| a["text"] == b["text"] && segment_dtw_bounds(a).ok() == segment_dtw_bounds(b).ok());
    let locale = languages.into_iter().max_by_key(|(_, count)| *count).map(|(locale, _)| locale).unwrap_or_else(|| "und".into());
    let result = serde_json::json!({"result":{"language":locale},"duration_ms":duration,"transcription":merged,"diagnostics":diagnostics});
    fs::write(output.with_extension("json"), serde_json::to_vec(&result).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok((format!("detected language: {locale}").into_bytes(), Vec::new()))
}

fn ends_sentence(value: &str) -> bool {
    value
        .trim_end_matches(['"', '”', '\'', '’', ')', ']', '»'])
        .ends_with(['.', '!', '?'])
}

fn ends_clause(value: &str) -> bool {
    value.trim_end_matches(['"', '”', '\'', '’', ')', ']', '»'])
        .ends_with([';', ':', ','])
}

fn is_french_glue_word(value: &str) -> bool {
    matches!(
        normalized_word(value).as_str(),
        "à" | "au" | "aux" | "avec" | "car" | "ce" | "ces" | "cet" | "cette" | "chez"
            | "dans" | "de" | "des" | "du" | "en" | "et" | "la" | "le" | "les" | "leur"
            | "leurs" | "mais" | "ni" | "notre" | "nos" | "ou" | "par" | "pour" | "que"
            | "quel" | "quelle" | "quelles" | "quels" | "qui" | "sans" | "ses" | "son"
            | "sous" | "sur" | "un" | "une" | "vers" | "votre" | "vos"
    ) || value.ends_with('\'')
        || value.ends_with('’')
        || value.ends_with('-')
}

fn bad_subtitle_break(left: &str, right: &str) -> bool {
    is_french_glue_word(left)
        || right.starts_with(|character: char| matches!(character, ',' | ';' | ':' | '.' | '!' | '?'))
}

fn starts_french_clause(value: &str) -> bool {
    matches!(
        normalized_word(value).as_str(),
        "car" | "cependant" | "donc" | "dont" | "lorsque" | "mais" | "où" | "puisque"
            | "quand" | "que" | "qui"
    )
}

fn wrapped_subtitle_lines(words: &[TimedSubtitleWord]) -> Option<Vec<String>> {
    let text = words
        .iter()
        .map(|word| word.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    if text.chars().count() <= SUBTITLE_MAX_LINE_CHARS
        && words.len() <= SUBTITLE_MAX_WORDS_PER_LINE
    {
        return Some(vec![text]);
    }
    let mut best: Option<(usize, usize, String, String)> = None;
    for split in 1..words.len() {
        if bad_subtitle_break(&words[split - 1].text, &words[split].text) {
            continue;
        }
        let first = words[..split]
            .iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let second = words[split..]
            .iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let first_length = first.chars().count();
        let second_length = second.chars().count();
        if first_length > SUBTITLE_MAX_LINE_CHARS
            || second_length > SUBTITLE_MAX_LINE_CHARS
            || split > SUBTITLE_MAX_WORDS_PER_LINE
            || words.len() - split > SUBTITLE_MAX_WORDS_PER_LINE
        {
            continue;
        }
        let orphan_penalty = usize::from(split == 1 || words.len() - split == 1) * 100;
        let balance = first_length.abs_diff(second_length);
        let score = orphan_penalty + balance;
        if best.as_ref().map(|candidate| score < candidate.0).unwrap_or(true) {
            best = Some((score, split, first, second));
        }
    }
    best.map(|(_, _, first, second)| vec![first, second])
}

fn subtitle_boundary_score(words: &[TimedSubtitleWord], start: usize, end: usize) -> i32 {
    let word_count = end - start + 1;
    let current = &words[end];
    let next = words.get(end + 1);
    if next
        .map(|next_word| bad_subtitle_break(&current.text, &next_word.text))
        .unwrap_or(false)
    {
        return i32::MIN;
    }
    let punctuation_score = if ends_sentence(&current.text) {
        100
    } else if ends_clause(&current.text) {
        55
    } else {
        0
    };
    let clause_score = next
        .map(|next_word| starts_french_clause(&next_word.text))
        .map(i32::from)
        .unwrap_or(0)
        * 35;
    let target_penalty = word_count.abs_diff(SUBTITLE_TARGET_WORDS) as i32 * 4;
    let short_tail_penalty = next
        .map(|_| words.len().saturating_sub(end + 1))
        .filter(|remaining| *remaining <= 2)
        .map(|_| 45)
        .unwrap_or(0);
    punctuation_score + clause_score - target_penalty - short_tail_penalty
}

fn resegment_vtt(cues: &[RawSubtitleCue], duration: Option<u64>) -> Result<String, String> {
    let words = timed_words(cues);
    if words.is_empty() {
        return Err("Aucune parole n'a été détectée".to_string());
    }
    let mut output = String::from("WEBVTT\n\n");
    let mut start = 0usize;
    while start < words.len() {
        if words[start].sound_event {
            output.push_str(&format!("{} --> {}\n{}\n\n",
                format_vtt_time(words[start].start_ms),
                format_vtt_time(words[start].end_ms.max(words[start].start_ms + 1)),
                words[start].text));
            start += 1;
            continue;
        }
        let mut max_end = (start + SUBTITLE_MAX_WORDS).min(words.len()) - 1;
        for index in start + 1..=max_end {
            if words[index].sound_event
                || words[index].start_ms.saturating_sub(words[index - 1].end_ms) >= 500
                || words[index].end_ms.saturating_sub(words[start].start_ms) > 8000 {
                max_end = index - 1;
                break;
            }
        }
        let mut candidates = Vec::new();
        for end in start..=max_end {
            if wrapped_subtitle_lines(&words[start..=end]).is_none() {
                break;
            }
            let score = subtitle_boundary_score(&words[..=max_end], start, end);
            if score > i32::MIN {
                candidates.push((score, end));
            }
            if ends_sentence(&words[end].text) && end + 1 - start >= 2 {
                break;
            }
        }
        let end = candidates
            .into_iter()
            .max_by_key(|(score, end)| (*score, *end))
            .map(|(_, end)| end)
            .unwrap_or(start);
        let lines = wrapped_subtitle_lines(&words[start..=end])
            .ok_or_else(|| "Impossible de découper les sous-titres générés".to_string())?;
        let next_onset = words.get(end + 1).map(|word| word.start_ms).unwrap_or(u64::MAX);
        let display_end = words[end].end_ms.max(words[start].start_ms + 1000)
            .min(next_onset).min(duration.unwrap_or(u64::MAX));
        output.push_str(&format!(
            "{} --> {}\n{}\n\n",
            format_vtt_time(words[start].start_ms),
            format_vtt_time(display_end.max(words[start].start_ms + 1)),
            lines.join("\n")
        ));
        start = end + 1;
    }
    Ok(format!("{}\n", output.trim_end()))
}

#[cfg(test)]
fn normalize_vtt(source: &str) -> Result<String, String> {
    let normalized = source
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    if !normalized.trim_start().starts_with("WEBVTT") {
        return Err("Whisper n'a pas produit un fichier WebVTT valide".to_string());
    }
    let cues = parse_vtt_cues(&normalized);
    if cues.is_empty() {
        return Err("Aucune parole n'a été détectée".to_string());
    }
    resegment_vtt(&cues, None)
}

fn normalize_transcript_text(source: &str) -> Result<String, String> {
    let normalized = source
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let paragraphs = normalized
        .split("\n\n")
        .map(|paragraph| {
            paragraph.lines().map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join(" ")
        })
        .filter(|paragraph| !paragraph.is_empty())
        .collect::<Vec<_>>();
    if paragraphs.is_empty() {
        return Err("Aucune parole n'a été détectée".to_string());
    }
    Ok(paragraphs.join("\n\n"))
}

fn finish_task(task_id: &str) {
    if let Ok(mut tasks) = subtitle_generation_tasks().lock() {
        tasks.remove(task_id);
    }
}

#[tauri::command]
pub fn start_subtitle_generation(
    app: tauri::AppHandle,
    task_id: String,
    project_path: String,
    block_id: String,
    asset_ref: Option<String>,
    options: SubtitleGenerationOptions,
    whisper_cli_path: String,
    whisper_small_model_path: Option<String>,
    whisper_medium_model_path: Option<String>,
) -> Result<SubtitleGenerationStartResult, String> {
    if task_id.len() > 160
        || task_id.is_empty()
        || !task_id.chars().all(|character| character.is_ascii_alphanumeric() || character == '-')
    {
        return Err("Identifiant de transcription invalide".to_string());
    }
    let engine = validate_engine(&whisper_cli_path);
    if !engine.valid {
        return Err(engine.error.unwrap_or_else(|| "Moteur Whisper indisponible".to_string()));
    }
    let model_validation = match options.model.as_str() {
        "small" => validate_model("small", whisper_small_model_path.as_deref().unwrap_or_default(),
        ),
        "medium" => validate_model("medium", whisper_medium_model_path.as_deref().unwrap_or_default(),
        ),
        _ => return Err("Modèle Whisper inconnu".to_string()),
    };
    if !model_validation.valid {
        return Err(model_validation.error.unwrap_or_else(|| "Modèle Whisper indisponible".to_string()));
    }
    let alignment_model = options.model.clone();
    let language = validate_language(&options.language)?;
    let ffmpeg = configured_ffmpeg_path_for_transcription()?;
    let output_kind = options.output_kind.unwrap_or_else(|| "subtitles".to_string());
    if !matches!(output_kind.as_str(), "subtitles" | "transcript") {
        return Err("Type de transcription inconnu".to_string());
    }
    let (source_ref, source_path) = if output_kind == "transcript" {
        transcription_media_asset_source(
            &project_path,
            asset_ref.as_deref().filter(|value| !value.trim().is_empty()).ok_or_else(|| {
                    "Aucun fichier audio n'est associé à cette transcription".to_string()
                })?,
        )?
    } else {
        subtitle_generation_video_source(&project_path, &block_id, asset_ref.as_deref())?
    };
    {
        let tasks = subtitle_generation_tasks()
            .lock()
            .map_err(|_| "Gestionnaire de transcription indisponible".to_string())?;
        if tasks.values().any(|task| task.project_path == project_path && task.block_id == block_id) {
            return Err("Une transcription est déjà en cours pour cette activité".to_string());
        }
    }
    let cancel = Arc::new(AtomicBool::new(false));
    subtitle_generation_tasks()
        .lock()
        .map_err(|_| "Gestionnaire de transcription indisponible".to_string())?
        .insert(task_id.clone(), SubtitleGenerationTask {
            project_path: project_path.clone(),
            block_id: block_id.clone(),
            cancel: cancel.clone(),
        },
        );
    let worker_task_id = task_id.clone();
    let engine_path = PathBuf::from(engine.path);
    let model_path = PathBuf::from(model_validation.path);
    thread::spawn(move || {
        let started_at = Instant::now();
        let temp_root = std::env::temp_dir()
            .join("paideia-subtitle-generation")
            .join(&worker_task_id);
        let audio_path = temp_root.join("audio.wav");
        let output_base = temp_root.join("draft");
        let output_json = temp_root.join("draft.json");
        let output_txt = temp_root.join("draft.txt");
        if let Err(error) = fs::create_dir_all(&temp_root) {
            emit_event(&app, SubtitleGenerationEvent {
                task_id: worker_task_id.clone(),
                state: "failed".to_string(),
                progress: 0.0,
                elapsed_seconds: started_at.elapsed().as_secs_f64(),
                error: Some(format!("Impossible de préparer les fichiers temporaires : {error}")),
                vtt_content: None,
                text_content: None,
                suggested_file_name: None,
                detected_language: None,
            },
            );
            finish_task(&worker_task_id);
            return;
        }
        emit_event(&app, SubtitleGenerationEvent {
            task_id: worker_task_id.clone(),
            state: "extracting-audio".to_string(),
            progress: 5.0,
            elapsed_seconds: 0.0,
            error: None,
            vtt_content: None,
            text_content: None,
            suggested_file_name: None,
            detected_language: None,
        },
        );
        let mut ffmpeg_command = Command::new(&ffmpeg);
        ffmpeg_command.args([
            "-hide_banner", "-loglevel", "error", "-y", "-i"]);
        ffmpeg_command.arg(&source_path);
        ffmpeg_command.args(["-vn", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le"]);
        ffmpeg_command.arg(&audio_path);
        let extraction = run_cancellable_process(ffmpeg_command, cancel.clone(), || {
            emit_event(&app, SubtitleGenerationEvent {
                task_id: worker_task_id.clone(),
                state: "extracting-audio".to_string(),
                progress: 15.0,
                elapsed_seconds: started_at.elapsed().as_secs_f64(),
                error: None,
                vtt_content: None,
                text_content: None,
                suggested_file_name: None,
                detected_language: None,
            },
            );
        });
        if let Err(error) = extraction {
            let cancelled = error == "__CANCELLED__";
            emit_event(&app, SubtitleGenerationEvent {
                task_id: worker_task_id.clone(),
                state: if cancelled { "cancelled" } else { "failed" }.to_string(),
                progress: 15.0,
                elapsed_seconds: started_at.elapsed().as_secs_f64(),
                error: (!cancelled).then_some(if error.trim().is_empty() {
                    "Impossible d'extraire la piste audio".to_string()
                } else {
                    error
                }),
                vtt_content: None,
                text_content: None,
                suggested_file_name: None,
                detected_language: None,
            },
            );
            let _ = fs::remove_dir_all(&temp_root);
            finish_task(&worker_task_id);
            return;
        }
        emit_event(&app, SubtitleGenerationEvent {
            task_id: worker_task_id.clone(),
            state: "transcribing".to_string(),
            progress: 30.0,
            elapsed_seconds: started_at.elapsed().as_secs_f64(),
            error: None,
            vtt_content: None,
            text_content: None,
            suggested_file_name: None,
            detected_language: None,
        },
        );
        let mut on_tick = || {
            emit_event(&app, SubtitleGenerationEvent {
                task_id: worker_task_id.clone(),
                state: "transcribing".to_string(),
                progress: 60.0,
                elapsed_seconds: started_at.elapsed().as_secs_f64(),
                error: None,
                vtt_content: None,
                text_content: None,
                suggested_file_name: None,
                detected_language: None,
            },
            );
        };
        let transcription = if output_kind == "subtitles" {
            run_windowed_subtitles(&engine_path, &model_path, &alignment_model, &language,
                &audio_path, &output_base, cancel, &mut on_tick)
        } else {
            let mut command = Command::new(&engine_path);
            command.arg("-m").arg(&model_path).arg("-f").arg(&audio_path)
                .arg("-l").arg(&language).arg("-otxt").arg("-of").arg(&output_base);
            run_cancellable_process(command, cancel, &mut on_tick)
        };
        let event = match transcription {
            Err(error) if error == "__CANCELLED__" => SubtitleGenerationEvent {
                task_id: worker_task_id.clone(),
                state: "cancelled".to_string(),
                progress: 60.0,
                elapsed_seconds: started_at.elapsed().as_secs_f64(),
                error: None,
                vtt_content: None,
                text_content: None,
                suggested_file_name: None,
                detected_language: None,
            },
            Err(error) => SubtitleGenerationEvent {
                task_id: worker_task_id.clone(),
                state: "failed".to_string(),
                progress: 60.0,
                elapsed_seconds: started_at.elapsed().as_secs_f64(),
                error: Some(error),
                vtt_content: None,
                text_content: None,
                suggested_file_name: None,
                detected_language: None,
            },
            Ok((stdout, stderr)) => {
                let result_language = if language == "auto" {
                    detected_whisper_language(&stdout, &stderr).unwrap_or_else(|| "und".to_string())
                } else {
                    language.clone()
                };
                match fs::read_to_string(if output_kind == "transcript" { &output_txt } else { &output_json })
                    .map_err(|error| error.to_string())
                    .and_then(|content| {
                    if output_kind == "transcript" { normalize_transcript_text(&content) } else { normalize_whisper_json(&content) }
                })
                {
                Ok(generated_content) => {
                    let stem = Path::new(&source_ref)
                        .file_stem()
                        .and_then(|value| value.to_str())
                        .filter(|value| !value.trim().is_empty())
                        .unwrap_or("subtitles");
                    SubtitleGenerationEvent {
                        task_id: worker_task_id.clone(),
                        state: "completed".to_string(),
                        progress: 100.0,
                        elapsed_seconds: started_at.elapsed().as_secs_f64(),
                        error: None,
                        vtt_content: (output_kind == "subtitles").then_some(generated_content.clone()),
                        text_content: (output_kind == "transcript").then_some(generated_content),
                        suggested_file_name: Some(format!("{stem}.{}", if output_kind == "transcript" { "txt" } else { "vtt" })),
                        detected_language: Some(result_language),
                    }
                }
                Err(error) => SubtitleGenerationEvent {
                    task_id: worker_task_id.clone(),
                    state: "failed".to_string(),
                    progress: 100.0,
                    elapsed_seconds: started_at.elapsed().as_secs_f64(),
                    error: Some(error),
                    vtt_content: None,
                    text_content: None,
                    suggested_file_name: None,
                    detected_language: None,
                },
                }
            }
        };
        emit_event(&app, event);
        let _ = fs::remove_dir_all(&temp_root);
        finish_task(&worker_task_id);
    });
    Ok(SubtitleGenerationStartResult { task_id })
}

#[tauri::command]
pub fn cancel_subtitle_generation(task_id: String) -> Result<(), String> {
    let tasks = subtitle_generation_tasks()
        .lock()
        .map_err(|_| "Gestionnaire de transcription indisponible".to_string())?;
    let task = tasks
        .get(&task_id)
        .ok_or_else(|| "Tâche de transcription introuvable".to_string())?;
    task.cancel.store(true, Ordering::Relaxed);
    Ok(())
}

pub fn cancel_all_subtitle_generations() -> bool {
    let Ok(tasks) = subtitle_generation_tasks().lock() else {
        return false;
    };
    if tasks.is_empty() {
        return false;
    }
    for task in tasks.values() {
        task.cancel.store(true, Ordering::Relaxed);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{detected_whisper_language, normalize_transcript_text, normalize_vtt, normalize_whisper_json, normalized_path, validate_language,
    };

    fn aligned_word(text: &str, from_ms: u64, to_ms: u64) -> serde_json::Value {
        let boundary = text.char_indices().nth(text.chars().count() / 2).map(|(index, _)| index).unwrap_or(0);
        let tokens = if boundary > 0 {
            serde_json::json!([{"text":&text[..boundary],"t_dtw":from_ms / 10},
                {"text":&text[boundary..],"t_dtw":to_ms / 10}])
        } else { serde_json::json!([{"text":text,"t_dtw":from_ms / 10}]) };
        serde_json::json!({"text":text,"offsets":{"from":0,"to":1},"tokens":tokens})
    }

    #[test]
    fn subtitle_generation_accepts_supported_languages() {
        assert_eq!(validate_language("FR").unwrap(), "fr");
        assert_eq!(validate_language(" auto ").unwrap(), "auto");
        assert!(validate_language("co").is_err());
        assert!(validate_language("sc").is_err());
        assert!(validate_language("ga").is_err());
        assert!(validate_language("xx").is_err());
    }

    #[test]
    fn subtitle_generation_normalizes_webvtt() {
        let result = normalize_vtt("\u{feff}WEBVTT\r\n\r\n00:00:00.000 --> 00:00:01.000\r\nBonjour\r\n")
            .unwrap();
        assert_eq!(
            result,
            "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nBonjour\n"
        );
    }

    #[test]
    fn subtitle_generation_rejects_empty_webvtt() {
        assert!(normalize_vtt("WEBVTT\n\n").is_err());
        assert!(normalize_vtt("not-vtt").is_err());
    }

    #[test]
    fn subtitle_generation_reads_whisper_detected_language() {
        let stderr = b"whisper_full_with_state: auto-detected language: fr (p = 0.991)";
        assert_eq!(detected_whisper_language(&[], stderr).as_deref(), Some("fr"));
        assert_eq!(detected_whisper_language(b"detected language: DE", &[]).as_deref(), Some("de"));
        assert_eq!(detected_whisper_language(b"transcription completed", &[]), None);
    }

    #[test]
    fn transcript_generation_normalizes_paragraphs_without_timestamps() {
        let result = normalize_transcript_text("\u{feff} Première ligne.\r\nDeuxième ligne.\r\n\r\n Nouveau paragraphe. \r\n",
        )
            .expect("normalize generated transcript");
        assert_eq!(result, "Première ligne. Deuxième ligne.\n\nNouveau paragraphe.");
        assert!(normalize_transcript_text(" \r\n ").is_err());
    }

    #[test]
    fn subtitle_generation_resegments_long_whisper_lines_for_readability() {
        let text = "Bonjour et bienvenue, je serai votre guide pour cette première séquence qui pose les fondations de votre formation, car avant d'agir, il faut d'abord comprendre notre environnement. Nous avancerons en trois temps. Dans la première section, nous aborderons les grands enjeux de la cybersécurité.";
        let segments = text.split_whitespace().enumerate().map(|(index, word)| {
            aligned_word(word, index as u64 * 300, (index as u64 + 1) * 300)
        }).collect::<Vec<_>>();
        let result = normalize_whisper_json(&serde_json::json!({"transcription": segments}).to_string()).expect("resegment word timestamps");
        let text_lines = result
            .lines()
            .filter(|line| !line.is_empty() && *line != "WEBVTT" && !line.contains("-->"))
            .collect::<Vec<_>>();

        assert!(text_lines
            .iter()
            .all(|line| line.chars().count() <= 42));
        assert!(text_lines
            .iter()
            .all(|line| line.split_whitespace().count() <= 8));
        assert!(!result.contains("pose les\nfondations"));
        assert!(!result.contains("de la\ncybersécurité"));
        assert!(result.matches(" --> ").count() > 4);
    }

    #[test]
    fn subtitle_generation_omits_nonverbal_events_and_preserves_speech_pauses() {
        let source = serde_json::json!({"transcription": [
            {"text":"[Musique]", "offsets":{"from":1000,"to":12000}},
            aligned_word("Bonjour", 12500, 13000),
            aligned_word("bonjour", 13000, 13500),
            aligned_word("Reprise", 20000, 20500),
            {"text":"[Bruit de porte]", "offsets":{"from":22000,"to":24000}},
            {"text":"...", "offsets":{"from":25000,"to":29000}}
        ]});
        let output = normalize_whisper_json(&source.to_string()).unwrap();
        let cues = super::parse_vtt_cues(&output);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text, "Bonjour bonjour");
        assert_eq!((cues[0].start_ms, cues[0].end_ms), (12500,13800));
        assert_eq!(cues[1].start_ms, 20000);
    }

    #[test]
    fn subtitle_generation_rejects_missing_word_timestamps() {
        assert!(normalize_whisper_json(r#"{"transcription":[{"text":"Bonjour"}]}"#).is_err());
        assert!(normalize_whisper_json(r#"{"transcription":[{"text":"Bonjour","offsets":{"from":2000,"to":1000}}]}"#).is_err());
    }

    #[test]
    fn subtitle_generation_does_not_blacklist_legitimate_words() {
        let source = serde_json::json!({"transcription":[
            aligned_word("Amara.org", 1000, 2000)
        ]});
        assert!(normalize_whisper_json(&source.to_string()).unwrap().contains("Amara.org"));
    }

    #[test]
    fn subtitle_generation_discards_words_collapsed_on_one_acoustic_instant() {
        let source = serde_json::json!({"transcription":[
            aligned_word("Bonjour", 1000, 1400),
            aligned_word("texte", 5000, 5000),
            aligned_word("sans", 5000, 5000),
            aligned_word("ancrage", 5000, 5000),
            aligned_word("fin", 7000, 7400)
        ]});
        let output = normalize_whisper_json(&source.to_string()).unwrap();
        assert!(output.contains("Bonjour"));
        assert!(output.contains("fin"));
        assert!(!output.contains("ancrage"));
    }

    #[test]
    fn subtitle_generation_uses_dtw_clock_instead_of_coarse_offsets() {
        let source = serde_json::json!({"transcription":[
            {"text":"Dans", "offsets":{"from":870,"to":2000},
                "tokens":[{"text":" Dans","t_dtw":1340}]},
            {"text":"le", "offsets":{"from":2000,"to":3000},
                "tokens":[{"text":" le","t_dtw":1358}]},
            {"text":"cadre", "offsets":{"from":3000,"to":5500},
                "tokens":[{"text":" cadre","t_dtw":1370}]}
        ]});
        let output = normalize_whisper_json(&source.to_string()).unwrap();
        let raw = super::aligned_whisper_cues(&source).unwrap();
        assert_eq!((raw[0].start_ms, raw[2].end_ms), (13400, 13700));
        assert!(output.contains("00:00:13.400 -->"));
        assert!(!output.contains("00:00:00.870"));
    }

    #[test]
    fn subtitle_windows_cover_any_duration_once_with_context_on_both_sides() {
        for duration in [1, 19_000, 40_000, 40_001, 125_980, 132_373, 3_600_000] {
            let windows = super::subtitle_windows(duration);
            assert_eq!(windows.first().unwrap().keep_from_ms, 0);
            assert_eq!(windows.last().unwrap().keep_to_ms, duration);
            assert!(windows.windows(2).all(|pair| pair[0].keep_to_ms == pair[1].keep_from_ms));
            assert!(windows.iter().all(|window| window.from_ms <= window.keep_from_ms
                && window.to_ms >= window.keep_to_ms && window.to_ms <= duration
                && window.to_ms - window.from_ms <= 45_000));
        }
    }

    #[test]
    fn subtitle_window_join_preserves_a_word_straddling_two_alignment_clocks() {
        let mut previous = vec![aligned_word("Ne", 18780, 18780),
            aligned_word("pas", 18960, 18960), aligned_word("toucher", 19200, 19300),
            aligned_word("le", 19420, 19420), aligned_word("patient.", 20100, 20300)];
        let next = vec![aligned_word("Ne", 18700, 18700),
            aligned_word("pas", 18940, 18940), aligned_word("toucher", 19200, 19300),
            aligned_word("le", 19460, 19460), aligned_word("patient.\"", 19860, 20200),
            aligned_word("Suite", 24740, 25000)];
        super::stitch_subtitle_window(&mut previous, next, 20000);
        let words = previous.iter().map(|segment| super::normalized_word(segment["text"].as_str().unwrap())).collect::<Vec<_>>();
        assert_eq!(words, ["ne", "pas", "toucher", "le", "patient", "suite"]);
    }

    #[test]
    fn subtitle_display_intervals_are_readable_and_stop_at_media_end() {
        let source = serde_json::json!({"duration_ms":5100,"transcription":[
            aligned_word("Bonjour", 1000, 1000), aligned_word("fin", 5000, 5000)
        ]});
        let cues = super::parse_vtt_cues(&normalize_whisper_json(&source.to_string()).unwrap());
        assert_eq!((cues[0].start_ms, cues[0].end_ms), (1000, 2000));
        assert_eq!((cues[1].start_ms, cues[1].end_ms), (5000, 5100));
    }

    #[test]
    #[ignore = "requires PAIDEIA_WHISPER_AUDIO, PAIDEIA_WHISPER_MODEL and PAIDEIA_WHISPER_OUTPUT_DIR"]
    fn subtitle_generation_runs_the_production_pipeline_on_real_audio() {
        let audio = std::path::PathBuf::from(std::env::var("PAIDEIA_WHISPER_AUDIO").unwrap());
        let model = std::path::PathBuf::from(std::env::var("PAIDEIA_WHISPER_MODEL").unwrap());
        let engine = std::path::PathBuf::from(std::env::var("PAIDEIA_WHISPER_ENGINE").unwrap());
        let directory = std::path::PathBuf::from(std::env::var("PAIDEIA_WHISPER_OUTPUT_DIR").unwrap());
        std::fs::create_dir_all(&directory).unwrap();
        let output = directory.join("draft");
        assert!(!output.with_extension("json").exists());
        let duration = super::pcm_wav_duration_ms(&audio).unwrap();
        super::run_windowed_subtitles(&engine, &model, "medium", "fr", &audio, &output,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)), || {}).unwrap();
        let raw = std::fs::read_to_string(output.with_extension("json")).unwrap();
        let vtt = normalize_whisper_json(&raw).unwrap();
        let cues = super::parse_vtt_cues(&vtt);
        assert!(!cues.is_empty());
        assert!(cues.iter().all(|cue| cue.end_ms <= duration + 100));
        assert!(cues.windows(2).all(|pair| pair[0].end_ms <= pair[1].start_ms), "overlapping subtitles");
        assert!(cues.iter().all(|cue| cue.end_ms - cue.start_ms >= 200), "unreadably short subtitle in review corpus");
        assert!(!cues.iter().any(|cue| cue.text.contains('[')));
        let normalize = |text: &str| text.chars().flat_map(char::to_lowercase)
            .map(|c| if c.is_alphanumeric() {c} else {' '}).collect::<String>()
            // Recognition may spell a number or use its digit. This comparison
            // changes test expectations only, never generated subtitle content.
            .split_whitespace().map(|word| if word == "2" { "deux" } else { word })
            .collect::<Vec<_>>().join(" ");
        let text = normalize(&cues.iter().map(|cue| cue.text.as_str()).collect::<Vec<_>>().join(" "));
        if let Ok(expected) = std::env::var("PAIDEIA_WHISPER_EXPECT") {
            for phrase in serde_json::from_str::<Vec<String>>(&expected).unwrap() {
                assert!(text.contains(&normalize(&phrase)), "missing spoken phrase: {phrase}");
            }
        }
        assert!(!text.contains("amara"));
        assert!(!text.contains("sous titrage"));
        let mut srt = String::new();
        for (index, block) in vtt.split("\n\n").filter(|block| block.contains("-->")).enumerate() {
            let mut lines = block.lines();
            srt.push_str(&format!("{}\n{}\n{}\n\n", index + 1,
                lines.next().unwrap().replace('.', ","), lines.collect::<Vec<_>>().join("\n")));
        }
        std::fs::write(directory.join("sous-titres.vtt"), vtt).unwrap();
        std::fs::write(directory.join("sous-titres.srt"), srt).unwrap();
        println!("Production pipeline verified: {} segments, duration {} ms, {}", cues.len(), duration, directory.display());
    }

    #[test]
    #[ignore = "requires PAIDEIA_WHISPER_REVIEW_JSON and PAIDEIA_WHISPER_REVIEW_OUTPUT"]
    fn subtitle_generation_writes_real_review_files_without_replacing_project_subtitles() {
        let input = std::env::var("PAIDEIA_WHISPER_REVIEW_JSON").expect("engine JSON");
        let output = std::path::PathBuf::from(std::env::var("PAIDEIA_WHISPER_REVIEW_OUTPUT").expect("review file base"));
        let vtt = normalize_whisper_json(&std::fs::read_to_string(input).unwrap()).unwrap();
        let cues = super::parse_vtt_cues(&vtt);
        assert!(!vtt.to_lowercase().contains("amara"));
        assert!(!vtt.to_lowercase().contains("sous-titrage"));
        assert!(!vtt.to_lowercase().contains("sous-titres"));
        assert!(cues.iter().filter(|cue| cue.text.contains("Musique")).all(|cue| cue.text == "[Musique]"));
        assert!(cues.windows(2).all(|pair| pair[0].end_ms <= pair[1].start_ms));
        assert!(cues.iter().filter(|cue| !cue.text.starts_with('[')).all(|cue| cue.end_ms - cue.start_ms <= 8000));
        assert!(cues.iter().find(|cue| cue.text.contains("Face à")).unwrap().start_ms >= 12000);
        assert!(cues.iter().find(|cue| cue.text.contains("Si pas")).unwrap().start_ms >= 42000);
        assert!(cues.iter().filter(|cue| !cue.text.starts_with('[')).last().unwrap().end_ms < 106000);
        let mut srt = String::new();
        for (index, block) in vtt.split("\n\n").filter(|block| block.contains("-->")).enumerate() {
            let mut lines = block.lines();
            let timing = lines.next().unwrap().replace('.', ",");
            srt.push_str(&format!("{}\n{}\n{}\n\n", index + 1, timing, lines.collect::<Vec<_>>().join("\n")));
        }
        assert!(!output.with_extension("vtt").exists());
        assert!(!output.with_extension("srt").exists());
        std::fs::write(output.with_extension("vtt"), vtt).unwrap();
        std::fs::write(output.with_extension("srt"), srt).unwrap();
        println!("Review subtitles: {} ({} segments)", output.display(), cues.len());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn whisper_paths_hide_windows_extended_length_prefixes() {
        assert_eq!(
            normalized_path(r"\\?\C:\whisper\bin\whisper-cli.exe"),
            std::path::PathBuf::from(r"C:\whisper\bin\whisper-cli.exe")
        );
        assert_eq!(
            normalized_path(r"\\?\UNC\server\share\whisper-cli.exe"),
            std::path::PathBuf::from(r"\\server\share\whisper-cli.exe")
        );
    }
}
