use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MediaEntry {
    pub path: String,
    pub name: String,
    pub folder: String,
    pub artist: String,
    pub is_folder: bool,
    pub is_audio: bool,
    pub size_bytes: u64,
    pub duration_ms: i64,
    pub position_ms: i64,
    pub watched: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlaylistRecord {
    pub id: String,
    pub name: String,
    pub items: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BookmarkRecord {
    pub path: String,
    pub time_ms: i64,
    pub label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppState {
    pub onboarding_done: bool,
    pub theme_mode: i32,   // 0 = Dark, 1 = Light, 2 = System
    pub accent_index: i32, // 0..8
    pub language: String,
    pub confirm_dialogs: bool,
    pub auto_updates: bool,
    pub developer_mode: bool,
    pub save_log: bool,
    pub log_path: String,
    pub log_level: String,
    pub media_folders: Vec<String>,
    pub recent: Vec<MediaEntry>,
    pub playlists: Vec<PlaylistRecord>,
    pub bookmarks: Vec<BookmarkRecord>,
    pub frequent_folders: Vec<String>,
    pub toolbar_items: Vec<String>,
    pub eq_enabled: bool,
    pub eq_preset_index: i32,
    pub eq_preamp: f32,
    pub eq_bands: [f32; 10],
    pub subtitle_delay_ms: i64,
    pub audio_delay_ms: i64,
    pub default_sub_lang: String,
    pub embedded_sub_format: bool,
    pub sub_autodetect: String,
    pub sub_font: String,
    pub sub_text_color: String,
    pub sub_outline_color: String,
    pub sub_text_scale: i32,
    pub sub_text_opacity: i32,
    pub sub_outline_thickness: i32,
    pub sub_bg_opacity: i32,
    pub sub_bg_color: String,
    pub sub_shadow_opacity: i32,
    pub sub_margin: i32,
    pub show_shortcut_osd: bool,
    // Interface / Privacy / Controls / Playback / Video / Network / Performance / Recording
    pub save_history: bool,
    pub start_in_player: bool,
    pub default_miniplayer_floating: bool,
    pub wheel_volume_step: i32,
    pub skip_interval_sec: i32,
    pub default_rate: f32,
    pub auto_resume: bool,
    pub default_repeat: bool,
    pub default_shuffle: bool,
    pub default_crop: String,
    pub default_aspect: String,
    pub hw_accel: bool,
    pub network_caching_ms: u32,
    pub file_caching_ms: u32,
    pub output_dir: String,
}

impl Default for AppState {
    fn default() -> Self {
        let mut folders = Vec::new();
        if let Some(home) = user_home_dir() {
            let videos = home.join("Videos");
            if videos.is_dir() {
                folders.push(videos.to_string_lossy().into_owned());
            }
            let music = home.join("Music");
            if music.is_dir() {
                folders.push(music.to_string_lossy().into_owned());
            }
        }
        Self {
            onboarding_done: false,
            theme_mode: 0,
            accent_index: 0,
            language: "English".to_string(),
            confirm_dialogs: false,
            auto_updates: false,
            developer_mode: false,
            save_log: true,
            log_path: String::new(),
            log_level: "Errors only".to_string(),
            media_folders: folders.clone(),
            recent: Vec::new(),
            playlists: vec![
                PlaylistRecord {
                    id: "cool-songs".to_string(),
                    name: "Cool Songs".to_string(),
                    items: Vec::new(),
                },
                PlaylistRecord {
                    id: "watch-later".to_string(),
                    name: "Anime to Watch".to_string(),
                    items: Vec::new(),
                },
            ],
            bookmarks: Vec::new(),
            frequent_folders: folders,
            toolbar_items: vec![
                "backward-10".to_string(),
                "forward-10".to_string(),
            ],
            eq_enabled: false,
            eq_preset_index: 0,
            eq_preamp: 12.0,
            eq_bands: [0.0; 10],
            subtitle_delay_ms: 0,
            audio_delay_ms: 0,
            default_sub_lang: "English".to_string(),
            embedded_sub_format: false,
            sub_autodetect: "Contains movie name".to_string(),
            sub_font: "Arial".to_string(),
            sub_text_color: "#FFFFFF".to_string(),
            sub_outline_color: "#000000".to_string(),
            sub_text_scale: 100,
            sub_text_opacity: 100,
            sub_outline_thickness: 4,
            sub_bg_opacity: 0,
            sub_bg_color: "#000000".to_string(),
            sub_shadow_opacity: 50,
            sub_margin: 0,
            show_shortcut_osd: true,
            save_history: true,
            start_in_player: false,
            default_miniplayer_floating: true,
            wheel_volume_step: 5,
            skip_interval_sec: 10,
            default_rate: 1.0,
            auto_resume: true,
            default_repeat: false,
            default_shuffle: false,
            default_crop: "Default".to_string(),
            default_aspect: "Default".to_string(),
            hw_accel: true,
            network_caching_ms: 1000,
            file_caching_ms: 300,
            output_dir: default_output_dir(),
        }
    }
}

pub fn default_output_dir() -> String {
    user_home_dir()
        .map(|h| h.join("Pictures").to_string_lossy().into_owned())
        .unwrap_or_else(|| ".".to_string())
}

pub fn default_log_path() -> PathBuf {
    state_file_path()
        .parent()
        .map(|d| d.join("vlc-redesign.log"))
        .unwrap_or_else(|| PathBuf::from("vlc-redesign.log"))
}

pub fn append_log(state: &AppState, level: &str, msg: &str) {
    if !state.save_log {
        return;
    }
    let min_rank = match state.log_level.as_str() {
        "Debug" => 0,
        "Info" => 1,
        _ => 2, // "Errors only"
    };
    let rank = match level {
        "DEBUG" => 0,
        "INFO" => 1,
        _ => 2,
    };
    if rank < min_rank && !state.developer_mode {
        return;
    }
    let path = if state.log_path.trim().is_empty() {
        default_log_path()
    } else {
        PathBuf::from(state.log_path.trim())
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        use std::io::Write;
        let _ = writeln!(f, "[{ts}] [{level}] {msg}");
    }
}

fn parse_state_json(raw: &str) -> Result<AppState, serde_json::Error> {
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    serde_json::from_str::<AppState>(trimmed)
}

pub fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

pub fn default_videos_display() -> String {
    user_home_dir()
        .map(|h| h.join("Videos").to_string_lossy().into_owned())
        .unwrap_or_else(|| "~/Videos".to_string())
}

pub fn state_file_path() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let dir = PathBuf::from(appdata).join("vlc-redesign");
        let _ = fs::create_dir_all(&dir);
        return dir.join("state.json");
    }
    PathBuf::from("vlc-redesign-state.json")
}

impl AppState {
    pub fn load() -> Self {
        let path = state_file_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(parsed) = parse_state_json(&raw) {
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = state_file_path();
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }

    pub fn record_playback(
        &mut self,
        path: &str,
        title: &str,
        artist: &str,
        is_audio: bool,
        position_ms: i64,
        duration_ms: i64,
    ) {
        let p = Path::new(path);
        let folder_name = p
            .parent()
            .and_then(|d| d.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("Stream")
            .to_string();

        if let Some(parent) = p.parent() {
            let parent_str = parent.to_string_lossy().into_owned();
            if parent.is_dir() && !self.frequent_folders.contains(&parent_str) {
                self.frequent_folders.insert(0, parent_str);
                self.frequent_folders.truncate(12);
            }
        }

        if !self.save_history {
            return;
        }
        let watched = duration_ms > 0 && position_ms * 100 / duration_ms >= 90;
        self.recent.retain(|e| e.path != path);
        self.recent.insert(
            0,
            MediaEntry {
                path: path.to_string(),
                name: if title.is_empty() {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(path)
                        .to_string()
                } else {
                    title.to_string()
                },
                folder: folder_name,
                artist: artist.to_string(),
                is_folder: false,
                is_audio,
                size_bytes: fs::metadata(p).map(|m| m.len()).unwrap_or(0),
                duration_ms,
                position_ms,
                watched,
            },
        );
        self.recent.truncate(80);
    }

    pub fn update_progress(&mut self, path: &str, position_ms: i64, duration_ms: i64) {
        if let Some(item) = self.recent.iter_mut().find(|e| e.path == path) {
            item.position_ms = position_ms.max(0);
            if duration_ms > 0 {
                item.duration_ms = duration_ms;
                item.watched = position_ms * 100 / duration_ms >= 90;
            }
        }
    }
}

pub fn is_video_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "wmv" | "flv" | "m4v" | "ts" | "mpg" | "mpeg" | "3gp" | "ogv"
    )
}

pub fn is_audio_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp3" | "flac" | "wav" | "ogg" | "aac" | "m4a" | "opus" | "wma" | "alac" | "aiff"
    )
}

pub fn is_media_path(path: &Path) -> Option<bool> {
    let ext = path.extension()?.to_str()?;
    if is_video_ext(ext) {
        Some(false)
    } else if is_audio_ext(ext) {
        Some(true)
    } else {
        None
    }
}

fn scan_folder_media_kinds(dir: &Path, max_depth: usize) -> (bool, bool) {
    let mut has_video = false;
    let mut has_audio = false;
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    let mut visited = 0usize;
    while let Some((cur, depth)) = stack.pop() {
        if visited >= 256 || depth > max_depth {
            continue;
        }
        visited += 1;
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        for item in rd.flatten() {
            let p = item.path();
            if p.is_dir() {
                if depth < max_depth {
                    let name = item.file_name().to_string_lossy().into_owned();
                    if !name.starts_with('.') {
                        stack.push((p, depth + 1));
                    }
                }
            } else if let Some(is_audio) = is_media_path(&p) {
                if is_audio {
                    has_audio = true;
                } else {
                    has_video = true;
                }
                if has_video && has_audio {
                    return (true, true);
                }
            }
        }
    }
    (has_video, has_audio)
}

pub fn folder_matches_media_kind(dir: &Path, want_audio: bool) -> bool {
    let (has_video, has_audio) = scan_folder_media_kinds(dir, 2);
    let leaf = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if want_audio {
        if has_audio {
            return true;
        }
        if has_video {
            return false;
        }
        !matches!(leaf.as_str(), "videos" | "video" | "movies")
    } else {
        if has_video {
            return true;
        }
        if has_audio {
            return false;
        }
        !matches!(leaf.as_str(), "music" | "audio" | "songs")
    }
}

pub fn list_directory(dir: &Path, filter_mode: Option<bool>, recent: &[MediaEntry]) -> Vec<MediaEntry> {
    let mut entries = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return entries;
    };
    for item in rd.flatten() {
        let p = item.path();
        let name = item.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() {
            entries.push(MediaEntry {
                path: p.to_string_lossy().into_owned(),
                name,
                folder: dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Folder")
                    .to_string(),
                artist: String::new(),
                is_folder: true,
                is_audio: false,
                size_bytes: 0,
                duration_ms: 0,
                position_ms: 0,
                watched: false,
            });
        } else if let Some(is_audio) = is_media_path(&p) {
            if let Some(want_audio) = filter_mode {
                if is_audio != want_audio {
                    continue;
                }
            }
            let path_str = p.to_string_lossy().into_owned();
            let cached = recent.iter().find(|r| r.path == path_str);
            let size_bytes = item.metadata().map(|m| m.len()).unwrap_or(0);
            entries.push(MediaEntry {
                path: path_str,
                name,
                folder: dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Media")
                    .to_string(),
                artist: cached.map(|c| c.artist.clone()).unwrap_or_default(),
                is_folder: false,
                is_audio,
                size_bytes,
                duration_ms: cached.map(|c| c.duration_ms).unwrap_or(0),
                position_ms: cached.map(|c| c.position_ms).unwrap_or(0),
                watched: cached.map(|c| c.watched).unwrap_or(false),
            });
        }
    }
    entries
}

pub fn collect_media_from_roots(roots: &[String], want_audio: bool, recent: &[MediaEntry], limit: usize) -> Vec<MediaEntry> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut stack: Vec<(PathBuf, usize)> = roots
        .iter()
        .map(|r| (PathBuf::from(r), 0usize))
        .collect();

    while let Some((dir, depth)) = stack.pop() {
        if out.len() >= limit || depth > 3 {
            continue;
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for item in rd.flatten() {
            if out.len() >= limit {
                break;
            }
            let p = item.path();
            if p.is_dir() {
                let name = item.file_name().to_string_lossy().into_owned();
                if !name.starts_with('.') {
                    stack.push((p, depth + 1));
                }
            } else if let Some(is_audio) = is_media_path(&p) {
                if is_audio == want_audio {
                    let path_str = p.to_string_lossy().into_owned();
                    if seen.insert(path_str.clone()) {
                        let cached = recent.iter().find(|r| r.path == path_str);
                        out.push(MediaEntry {
                            path: path_str,
                            name: item.file_name().to_string_lossy().into_owned(),
                            folder: dir
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("Media")
                                .to_string(),
                            artist: cached.map(|c| c.artist.clone()).unwrap_or_default(),
                            is_folder: false,
                            is_audio,
                            size_bytes: item.metadata().map(|m| m.len()).unwrap_or(0),
                            duration_ms: cached.map(|c| c.duration_ms).unwrap_or(0),
                            position_ms: cached.map(|c| c.position_ms).unwrap_or(0),
                            watched: cached.map(|c| c.watched).unwrap_or(false),
                        });
                    }
                }
            }
        }
    }
    out
}

pub fn sort_entries(entries: &mut [MediaEntry], sort_mode: i32) {
    entries.sort_by(|a, b| {
        if a.is_folder != b.is_folder {
            return b.is_folder.cmp(&a.is_folder);
        }
        match sort_mode {
            1 => b.name.to_lowercase().cmp(&a.name.to_lowercase()),
            2 => b.size_bytes.cmp(&a.size_bytes),
            3 => a.is_audio.cmp(&b.is_audio).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        }
    });
}

pub fn format_time_ms(ms: i64) -> String {
    let total_sec = (ms.max(0)) / 1000;
    let h = total_sec / 3600;
    let m = (total_sec % 3600) / 60;
    let s = total_sec % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_durations_cleanly() {
        assert_eq!(format_time_ms(0), "00:00:00");
        assert_eq!(format_time_ms(130_000), "00:02:10");
        assert_eq!(format_time_ms(3_723_000), "01:02:03");
        assert_eq!(format_time_ms(-500), "00:00:00");
    }

    #[test]
    fn detects_media_extensions() {
        assert_eq!(is_media_path(Path::new("movie.MKV")), Some(false));
        assert_eq!(is_media_path(Path::new("song.flac")), Some(true));
        assert_eq!(is_media_path(Path::new("notes.txt")), None);
    }

    #[test]
    fn parses_state_json_with_utf8_bom() {
        let raw = "\u{feff}{\"onboarding_done\":true,\"theme_mode\":1}";
        let st = parse_state_json(raw).expect("BOM-prefixed state JSON should parse");
        assert!(st.onboarding_done);
        assert_eq!(st.theme_mode, 1);
    }

    #[test]
    fn records_and_updates_playback_history() {
        let mut st = AppState::default();
        st.record_playback(r"C:\Videos\ep1.mp4", "Episode 1", "", false, 0, 100_000);
        assert_eq!(st.recent.len(), 1);
        assert!(!st.recent[0].watched);

        st.update_progress(r"C:\Videos\ep1.mp4", 95_000, 100_000);
        assert!(st.recent[0].watched);
    }

    #[test]
    fn filters_root_folders_by_media_kind() {
        let base = std::env::temp_dir().join("vlc_folder_kind_test");
        let _ = fs::remove_dir_all(&base);
        let vids = base.join("Movies");
        let mus = base.join("Albums");
        let empty_music = base.join("Music");
        let empty_custom = base.join("CustomFolder");
        fs::create_dir_all(&vids).unwrap();
        fs::create_dir_all(&mus).unwrap();
        fs::create_dir_all(&empty_music).unwrap();
        fs::create_dir_all(&empty_custom).unwrap();
        fs::write(vids.join("clip.mp4"), b"").unwrap();
        fs::write(mus.join("track.mp3"), b"").unwrap();

        assert!(folder_matches_media_kind(&vids, false));
        assert!(!folder_matches_media_kind(&vids, true));
        assert!(!folder_matches_media_kind(&mus, false));
        assert!(folder_matches_media_kind(&mus, true));
        assert!(!folder_matches_media_kind(&empty_music, false));
        assert!(folder_matches_media_kind(&empty_music, true));
        assert!(folder_matches_media_kind(&empty_custom, false));
        assert!(folder_matches_media_kind(&empty_custom, true));

        let _ = fs::remove_dir_all(&base);
    }
}
