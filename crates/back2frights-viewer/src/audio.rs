//! Lightweight native audio playback for `pc/sound/*.raw` Ogg/Speex streams and `SqueakSample` PCM.

use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

/// Non-blocking audio player backed by PipeWire (`pw-play`), `ffplay`, or `paplay`.
///
/// Always kills any spawned playback child on `Drop` so audio stops cleanly when the viewer exits.
/// Degrades gracefully to a silent no-op when no sound directory or audio backend is present.
#[derive(Debug, Default)]
pub struct AudioPlayer {
    sound_dir: Option<PathBuf>,
    active_child: Option<Child>,
}

impl AudioPlayer {
    /// Create an audio player targeting `sound_dir` (e.g., `<game>/pc/sound`).
    pub fn new(sound_dir: Option<PathBuf>) -> Self {
        Self {
            sound_dir,
            active_child: None,
        }
    }

    /// Resolve a `pc/sound/<filename>` path under `sound_dir` (case-insensitive fallback).
    pub fn resolve_stream_file(&self, filename: &str) -> Option<PathBuf> {
        let dir = self.sound_dir.as_ref()?;
        let direct = dir.join(filename);
        if direct.is_file() {
            return Some(direct);
        }
        let target_lower = filename.to_ascii_lowercase();
        let entries = std::fs::read_dir(dir).ok()?;
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().to_ascii_lowercase() == target_lower {
                let path = entry.path();
                if path.is_file() {
                    return Some(path);
                }
            }
        }
        None
    }

    /// Fallback resolver when the cutscene's `SqueakStream` descriptor wasn't loaded in the
    /// current hunk set: matches `<2-char-prefix><top-6-hex-of-audio-hash>.raw` (case-insensitive),
    /// e.g. `0x4359b47b` -> `E34359b4.raw`.
    pub fn resolve_by_audio_hash(&self, audio_hash: u32) -> Option<PathBuf> {
        if audio_hash == 0 {
            return None;
        }
        let dir = self.sound_dir.as_ref()?;
        let suffix = format!("{:06x}.raw", audio_hash >> 8);
        let entries = std::fs::read_dir(dir).ok()?;
        let mut matches: Vec<PathBuf> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.ends_with(&suffix) {
                    let path = entry.path();
                    if path.is_file() {
                        return Some(path);
                    }
                }
                None
            })
            .collect();
        matches.sort();
        matches.into_iter().next()
    }

    /// Stop any currently playing audio stream.
    pub fn stop(&mut self) {
        if let Some(mut child) = self.active_child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Start playing an external audio file (such as an Ogg Vorbis `pc/sound/*.raw` stream).
    ///
    /// Returns `true` if a playback backend was spawned, `false` if unavailable.
    pub fn play_file(&mut self, path: &Path) -> bool {
        self.stop();
        if !path.is_file() {
            return false;
        }
        let candidates: &[(&str, &[&str])] = &[
            ("pw-play", &[]),
            ("ffplay", &["-nodisp", "-autoexit", "-loglevel", "quiet"]),
            ("paplay", &[]),
        ];
        for (bin, prefix_args) in candidates {
            if let Ok(child) = Command::new(bin)
                .args(*prefix_args)
                .arg(path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                self.active_child = Some(child);
                return true;
            }
        }
        false
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}
