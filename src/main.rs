#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod libvlc;
mod library;
mod win32_frame;

use libvlc::{FrameHub, PlaybackState, SubtitleStyle, VlcEngine, parse_hex_rgb};
use library::{
    AppState, BookmarkRecord, MediaEntry, PlaylistRecord, append_log, collect_media_from_roots,
    default_log_path, default_output_dir, default_videos_display, folder_matches_media_kind,
    format_time_ms, is_media_path, list_directory, sort_entries, state_file_path,
};
use slint::winit_030::{EventResult, winit};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering as AtomicOrdering};
use std::time::{Duration, Instant};

static SYNC_PENDING: AtomicBool = AtomicBool::new(false);
static CUTOUT_REDRAW_QUEUED: AtomicBool = AtomicBool::new(false);
static EXIT_FS_REAPPLY_PENDING: AtomicBool = AtomicBool::new(false);
static HAS_RENDERING_NOTIFIER: AtomicBool = AtomicBool::new(false);
static LAST_BAR_SCALE_BITS: AtomicU32 = AtomicU32::new(0);
static DEFERRED_SNAPSHOT: Mutex<Option<win32_frame::VideoGeomSnapshot>> = Mutex::new(None);

#[cfg(target_os = "windows")]
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

slint::include_modules!();

const ALL_TOOLBAR_CONTROLS: &[(&str, &str)] = &[
    ("playback-speed", "Playback Speed"),
    ("backward-10", "Backward 10s"),
    ("forward-10", "Forward 10s"),
    ("backward-15", "Backward 15s"),
    ("forward-15", "Forward 15s"),
    ("stop", "Stop"),
    ("repeat", "Repeat"),
    ("shuffle", "Shuffle"),
    ("record", "Record"),
    ("snapshot", "Snapshot"),
    ("pip", "Picture in Picture"),
    ("hdr", "HDR"),
    ("zoom", "Zoom"),
    ("chapters", "Chapters"),
    ("bookmark", "Bookmark"),
];

const SUB_AUTODETECT_MODES: &[&str] = &[
    "Disabled",
    "Any subtitle in folder",
    "Contains movie name",
    "Movie name + extra chars",
    "Exact movie name",
];

const LANGUAGES: &[&str] = &["English", "Español", "Français", "Deutsch"];
const LOG_LEVELS: &[&str] = &["Errors only", "Info", "Debug"];
const WHEEL_STEPS: &[i32] = &[2, 5, 10];
const SKIP_INTERVALS: &[i32] = &[5, 10, 15, 30];
const DEFAULT_RATES: &[f32] = &[0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];
const CROP_MODES: &[&str] = &["Default", "16:9", "21:9", "4:3"];
const ASPECT_MODES: &[&str] = &["Default", "16:9", "16:10", "4:3"];
const NET_CACHE_MS: &[u32] = &[150, 300, 1000, 2000, 5000];
const FILE_CACHE_MS: &[u32] = &[150, 300, 1000, 3000];

const SUB_FONTS: &[&str] = &[
    "Arial",
    "Segoe UI",
    "Calibri",
    "Verdana",
    "Tahoma",
    "Consolas",
    "Times New Roman",
    "Georgia",
    "Trebuchet MS",
];

fn slint_color_from_hex(raw: &str) -> slint::Color {
    let rgb = parse_hex_rgb(raw);
    slint::Color::from_rgb_u8(
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
    )
}

fn sub_style_from_state(state: &AppState) -> SubtitleStyle {
    SubtitleStyle {
        font: state.sub_font.clone(),
        text_color: state.sub_text_color.clone(),
        text_opacity: state.sub_text_opacity.clamp(10, 100),
        bold: state.embedded_sub_format,
        outline_color: state.sub_outline_color.clone(),
        outline_thickness: state.sub_outline_thickness.clamp(0, 10),
        bg_color: state.sub_bg_color.clone(),
        bg_opacity: state.sub_bg_opacity.clamp(0, 100),
        shadow_opacity: state.sub_shadow_opacity.clamp(0, 100),
        text_scale: state.sub_text_scale.clamp(50, 250),
        margin: state.sub_margin.clamp(0, 150),
    }
}

fn apply_sub_preset_to_state(state: &mut AppState, preset: &str) -> bool {
    match preset {
        "classic" | "reset" => {
            state.sub_font = "Arial".to_string();
            state.sub_text_color = "#FFFFFF".to_string();
            state.sub_text_opacity = 100;
            state.embedded_sub_format = false;
            state.sub_outline_color = "#000000".to_string();
            state.sub_outline_thickness = 4;
            state.sub_bg_color = "#000000".to_string();
            state.sub_bg_opacity = 0;
            state.sub_shadow_opacity = 50;
            state.sub_text_scale = 100;
            state.sub_margin = 0;
            true
        }
        "cinema" => {
            state.sub_font = "Segoe UI".to_string();
            state.sub_text_color = "#F5E663".to_string();
            state.sub_text_opacity = 100;
            state.embedded_sub_format = false;
            state.sub_outline_color = "#000000".to_string();
            state.sub_outline_thickness = 5;
            state.sub_bg_color = "#000000".to_string();
            state.sub_bg_opacity = 0;
            state.sub_shadow_opacity = 65;
            state.sub_text_scale = 110;
            state.sub_margin = 24;
            true
        }
        "boxed" => {
            state.sub_font = "Segoe UI".to_string();
            state.sub_text_color = "#FFFFFF".to_string();
            state.sub_text_opacity = 100;
            state.embedded_sub_format = false;
            state.sub_outline_color = "#000000".to_string();
            state.sub_outline_thickness = 0;
            state.sub_bg_color = "#000000".to_string();
            state.sub_bg_opacity = 75;
            state.sub_shadow_opacity = 0;
            state.sub_text_scale = 100;
            state.sub_margin = 16;
            true
        }
        "clean" => {
            state.sub_font = "Segoe UI".to_string();
            state.sub_text_color = "#FFFFFF".to_string();
            state.sub_text_opacity = 95;
            state.embedded_sub_format = false;
            state.sub_outline_color = "#0C0C0C".to_string();
            state.sub_outline_thickness = 2;
            state.sub_bg_color = "#000000".to_string();
            state.sub_bg_opacity = 0;
            state.sub_shadow_opacity = 40;
            state.sub_text_scale = 95;
            state.sub_margin = 10;
            true
        }
        _ => false,
    }
}

fn sync_sub_style_ui(ui: &AppWindow, state: &AppState) {
    ui.set_embedded_sub_format(state.embedded_sub_format);
    ui.set_sub_font(SharedString::from(&state.sub_font));
    ui.set_sub_text_color(SharedString::from(&state.sub_text_color));
    ui.set_sub_text_color_val(slint_color_from_hex(&state.sub_text_color));
    ui.set_sub_outline_color(SharedString::from(&state.sub_outline_color));
    ui.set_sub_outline_color_val(slint_color_from_hex(&state.sub_outline_color));
    ui.set_sub_bg_color(SharedString::from(&state.sub_bg_color));
    ui.set_sub_bg_color_val(slint_color_from_hex(&state.sub_bg_color));
    ui.set_sub_text_scale(state.sub_text_scale.clamp(50, 250));
    ui.set_sub_text_opacity(state.sub_text_opacity.clamp(10, 100));
    ui.set_sub_outline_thickness(state.sub_outline_thickness.clamp(0, 10));
    ui.set_sub_bg_opacity(state.sub_bg_opacity.clamp(0, 100));
    ui.set_sub_shadow_opacity(state.sub_shadow_opacity.clamp(0, 100));
    ui.set_sub_margin(state.sub_margin.clamp(0, 150));
}

fn schedule_sub_style_reload(c: &mut Controller, immediate: bool) {
    if let Some(ref mut vlc) = c.vlc {
        vlc.embedded_sub_format = c.state.embedded_sub_format;
        vlc.sub_style = sub_style_from_state(&c.state);
    }
    if !c.current_path.is_empty() {
        let delay = if immediate { 40 } else { 240 };
        c.sub_reload_at = Some(Instant::now() + Duration::from_millis(delay));
    }
}

fn reload_media_for_subtitle_style(ui: &AppWindow, c: &mut Controller) {
    if c.current_path.is_empty() {
        return;
    }
    let Some(ref mut vlc) = c.vlc else { return };
    let st = vlc.state();
    if !matches!(st, PlaybackState::Playing | PlaybackState::Paused | PlaybackState::Buffering | PlaybackState::Opening) {
        return;
    }
    if vlc.recording_path().is_some() {
        show_toast(ui, c, "Subtitle style saved (applies after recording stops)");
        return;
    }

    let time_ms = vlc.time_ms().max(0);
    let was_paused = st == PlaybackState::Paused;
    let (aud_id, _) = vlc.audio_tracks();
    let (sub_id, _) = vlc.subtitle_tracks();
    let rate = ui.get_playback_rate().clamp(0.25, 3.0);
    let crop = ui.get_active_crop().to_string();
    let aspect = ui.get_active_aspect().to_string();
    let vol = (ui.get_volume() * 100.0).round() as i32;
    let muted = ui.get_muted();
    let aud_delay = c.state.audio_delay_ms;
    let sub_delay = c.state.subtitle_delay_ms;
    let auto_fuzzy = sub_autodetect_fuzzy_of(&c.state.sub_autodetect);
    let emb_bold = c.state.embedded_sub_format;
    let sub_style = sub_style_from_state(&c.state);
    let path_str = c.current_path.clone();
    let is_url = path_str.contains("://");
    let manual_subs = c.manual_sub_files.clone();

    let eq_enabled = c.state.eq_enabled;
    let eq_preamp = c.state.eq_preamp;
    let eq_bands = c.state.eq_bands;
    let vid_adj_on = ui.get_video_adjust_enabled();
    let vid_b = ui.get_vid_brightness();
    let vid_c = ui.get_vid_contrast();
    let vid_h = ui.get_vid_hue();
    let vid_s = ui.get_vid_saturation();
    let vid_g = ui.get_vid_gamma();

    vlc.sub_autodetect_fuzzy = auto_fuzzy;
    vlc.embedded_sub_format = emb_bold;
    let _ = vlc.rebuild_instance_for_subtitle_style(sub_style);

    let ok = if is_url {
        vlc.open_url(&path_str).is_ok()
    } else {
        vlc.open_path_with_record(Path::new(&path_str), None, time_ms).is_ok()
    };
    if !ok {
        return;
    }
    if eq_enabled {
        vlc.apply_equalizer(true, eq_preamp, &eq_bands);
    }
    if vid_adj_on {
        vlc.set_video_adjust(true, vid_b, vid_c, vid_h.round() as i32, vid_s, vid_g);
    }
    vlc.set_rate(rate);
    vlc.set_crop(&crop);
    vlc.set_aspect_ratio(&aspect);
    vlc.set_volume(vol);
    vlc.set_mute(muted);
    vlc.set_audio_delay_ms(aud_delay);
    vlc.set_subtitle_delay_ms(sub_delay);
    for sub_path in &manual_subs {
        let _ = vlc.add_subtitle_file(sub_path);
    }
    if was_paused {
        vlc.pause();
    }
    c.tracks_synced_for.clear();
    c.cached_aud_tracks.clear();
    c.cached_sub_tracks.clear();
    c.pending_track_restore = Some((aud_id, sub_id, Instant::now() + Duration::from_millis(250)));
}

const SETTINGS_CAT_KEYWORDS: &[&str] = &[
    "general global appearance language theme dark light system accent startup update dialog confirm diagnostics log developer mode",
    "interface osd shortcut miniplayer floating docked start view home player",
    "privacy history clear recent bookmarks tracking",
    "controls hotkeys shortcuts keyboard mouse wheel volume step skip interval customize toolbar",
    "playback speed rate resume repeat shuffle defaults",
    "video crop aspect ratio snapshot hardware decoding",
    "audio equalizer eq preset preamp hz khz tracks delay sound",
    "subtitles sub autodetect matching osd font size color outline background shadow margin preset style appearance bold embedded delay",
    "library media folders watched scan directory",
    "network stream cache caching latency hls rtsp http buffer clear",
    "performance hardware acceleration dxva gpu software caching file diagnostics engine",
    "recording record snapshot output folder directory path mkv stream",
    "extensions plugins dll addons version state data folder",
];

fn compute_settings_cat_visible(query: &str) -> Vec<bool> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return vec![true; SETTINGS_CAT_KEYWORDS.len()];
    }
    SETTINGS_CAT_KEYWORDS
        .iter()
        .map(|kw| kw.contains(&q))
        .collect()
}

fn first_visible_category(vis: &[bool], current: i32) -> i32 {
    if vis.get(current as usize).copied().unwrap_or(false) {
        current
    } else {
        vis.iter()
            .position(|&v| v)
            .map(|i| i as i32)
            .unwrap_or(-1)
    }
}

fn sub_autodetect_fuzzy_of(mode: &str) -> u32 {
    match mode {
        "Disabled" => 0,
        "Any subtitle in folder" => 1,
        "Contains movie name" => 2,
        "Movie name + extra chars" => 3,
        "Exact movie name" => 4,
        _ => 2,
    }
}

fn is_valid_stream_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return false;
    }
    let Some(pos) = trimmed.find("://") else {
        return false;
    };
    let scheme = trimmed[..pos].to_ascii_lowercase();
    if !matches!(
        scheme.as_str(),
        "http" | "https" | "rtsp" | "rtsps" | "rtmp" | "rtmps" | "mms" | "udp" | "rtp" | "srt"
    ) {
        return false;
    }
    let rest = &trimmed[pos + 3..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.starts_with(':') {
        return false;
    }
    if let Some((_, host)) = authority.rsplit_once('@') {
        !host.is_empty() && !host.ends_with(':')
    } else {
        !authority.ends_with(':')
    }
}

fn is_nonblank_text(raw: &str) -> bool {
    !raw.trim().is_empty()
}

fn update_fullscreen_hover_hysteresis(
    prev_top: bool,
    prev_bottom: bool,
    cursor_y: Option<f32>,
    win_h: f32,
    left_btn_down: bool,
) -> (bool, bool) {
    let Some(y) = cursor_y else {
        return if left_btn_down {
            (prev_top, prev_bottom)
        } else {
            (false, false)
        };
    };
    let top = if prev_top && left_btn_down {
        true
    } else {
        y <= 44.0 || (prev_top && y < 92.0)
    };
    let bottom = if prev_bottom && left_btn_down {
        true
    } else {
        y >= (win_h - 60.0) || (prev_bottom && y > (win_h - 104.0))
    };
    (top, bottom)
}

fn advance_queue_on_end(
    queue_len: usize,
    queue_idx: usize,
    repeat: bool,
    shuffle: bool,
    played: &[usize],
    salt: usize,
) -> Option<usize> {
    if queue_len == 0 {
        return None;
    }
    if queue_len == 1 {
        return if repeat { Some(0) } else { None };
    }
    if shuffle {
        let unplayed: Vec<usize> = (0..queue_len)
            .filter(|i| *i != queue_idx && !played.contains(i))
            .collect();
        if !unplayed.is_empty() {
            return Some(unplayed[salt % unplayed.len()]);
        }
        if repeat {
            let mut next = (queue_idx + 1 + (salt % (queue_len - 1))) % queue_len;
            if next == queue_idx {
                next = (queue_idx + 1) % queue_len;
            }
            return Some(next);
        }
        return None;
    }
    if queue_idx + 1 < queue_len {
        Some(queue_idx + 1)
    } else if repeat {
        Some(0)
    } else {
        None
    }
}

fn shortcut_matches(cat: &str, act: &str, key: &str, query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    cat.to_ascii_lowercase().contains(&q)
        || act.to_ascii_lowercase().contains(&q)
        || key.to_ascii_lowercase().contains(&q)
}

fn any_shortcut_matches(skip_sec: i32, query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    let back = format!("Seek backward {skip_sec}s");
    let fwd = format!("Seek forward {skip_sec}s");
    let rows = [
        ("Basic", "Toggle fullscreen", "F"),
        ("Basic", "Exit fullscreen / close dialog", "Esc"),
        ("Basic", "Hide / show UI", "I / Ctrl + \\"),
        ("Playback", "Play / pause", "Space"),
        ("Playback", "Stop playback", "S"),
        ("Playback", "Next track", "N"),
        ("Playback", "Previous track", "P"),
        ("Playback", back.as_str(), "Left"),
        ("Playback", fwd.as_str(), "Right"),
        ("Playback", "Speed slower / faster", "[ / ]"),
        ("Playback", "Add quick bookmark", "Ctrl + B"),
        ("Audio", "Volume up / down", "Up / Down"),
        ("Audio", "Mute / unmute", "M"),
        ("App", "Open File(s)", "Ctrl + O"),
        ("App", "Open Folder", "Ctrl + F"),
        ("App", "Open Network Stream", "Ctrl + N"),
        ("App", "Settings", "Ctrl + P"),
        ("App", "Quit VLC", "Ctrl + Q"),
    ];
    rows.iter()
        .any(|&(c, a, k)| shortcut_matches(c, a, k, &q))
}

fn localized_section_label(sec: i32, lang_idx: i32) -> &'static str {
    match (sec, lang_idx) {
        (0, 1) => "Inicio",
        (0, 2) => "Accueil",
        (0, 3) => "Startseite",
        (0, _) => "Home",
        (1, 2) => "Vidéos",
        (1, _) => "Videos",
        (2, 1) => "Música",
        (2, 2) => "Musique",
        (2, 3) => "Musik",
        (2, _) => "Music",
        (3, 1) => "Red",
        (3, 2) => "Réseau",
        (3, 3) => "Netzwerk",
        (3, _) => "Network",
        (4, 1) => "Listas",
        (4, 2) => "Playlists",
        (4, 3) => "Wiedergabelisten",
        (4, _) => "Playlists",
        (_, 1) => "Recientes",
        (_, 2) => "Récents",
        (_, 3) => "Zuletzt",
        (_, _) => "Recent",
    }
}

fn localized_folder_tag(is_library: bool, lang_idx: i32) -> &'static str {
    if is_library {
        match lang_idx {
            1 => "Biblioteca",
            2 => "Bibliothèque",
            3 => "Mediathek",
            _ => "Library",
        }
    } else {
        match lang_idx {
            1 => "Carpeta",
            2 => "Dossier",
            3 => "Ordner",
            _ => "Folder",
        }
    }
}

fn lang_index_of(name: &str) -> i32 {
    LANGUAGES
        .iter()
        .position(|&l| l == name)
        .unwrap_or(0) as i32
}

struct Controller {
    vlc: Option<VlcEngine>,
    frame_hub: Option<Arc<FrameHub>>,
    state: AppState,
    section: i32,
    current_dir: Option<PathBuf>,
    selected_playlist_id: String,
    search_query: String,
    sort_mode: i32,
    back_stack: Vec<(i32, Option<PathBuf>)>,
    fwd_stack: Vec<(i32, Option<PathBuf>)>,
    queue: Vec<MediaEntry>,
    queue_idx: usize,
    shuffle_played: Vec<usize>,
    ended_handled: bool,
    current_path: String,
    current_duration_ms: i64,
    eq_presets: Vec<String>,
    toast_until: Option<Instant>,
    resume_offer_ms: Option<i64>,
    resume_until: Option<Instant>,
    tracks_synced_for: String,
    track_override_until: Option<Instant>,
    cached_aud_tracks: Vec<(i32, String)>,
    cached_sub_tracks: Vec<(i32, String)>,
    manual_sub_files: Vec<PathBuf>,
    sub_reload_at: Option<Instant>,
    pending_track_restore: Option<(i32, i32, Instant)>,
    toolbar_backup: Option<Vec<String>>,
    pending_confirm: Option<String>,
}

impl Controller {
    fn new() -> Self {
        let state = AppState::load();
        let initial_sub_style = sub_style_from_state(&state);
        let mut vlc = VlcEngine::try_new_with_options(state.hw_accel, &initial_sub_style).ok();
        if let Some(ref mut v) = vlc {
            v.network_caching_ms = state.network_caching_ms;
            v.file_caching_ms = state.file_caching_ms;
            v.sub_autodetect_fuzzy = sub_autodetect_fuzzy_of(&state.sub_autodetect);
            v.embedded_sub_format = state.embedded_sub_format;
            v.sub_style = initial_sub_style;
        }
        let frame_hub = vlc.as_ref().map(|v| Arc::clone(&v.frame_hub));
        let eq_presets = vlc
            .as_ref()
            .map(|v| v.equalizer_presets())
            .unwrap_or_else(|| vec!["Flat".to_string()]);
        let selected_playlist_id = state
            .playlists
            .first()
            .map(|p| p.id.clone())
            .unwrap_or_default();

        let mut ctrl = Self {
            vlc,
            frame_hub,
            state,
            section: 0,
            current_dir: None,
            selected_playlist_id,
            search_query: String::new(),
            sort_mode: 0,
            back_stack: Vec::new(),
            fwd_stack: Vec::new(),
            queue: Vec::new(),
            queue_idx: 0,
            shuffle_played: Vec::new(),
            ended_handled: false,
            current_path: String::new(),
            current_duration_ms: 0,
            eq_presets,
            toast_until: None,
            resume_offer_ms: None,
            resume_until: None,
            tracks_synced_for: String::new(),
            track_override_until: None,
            cached_aud_tracks: Vec::new(),
            cached_sub_tracks: Vec::new(),
            manual_sub_files: Vec::new(),
            sub_reload_at: None,
            pending_track_restore: None,
            toolbar_backup: None,
            pending_confirm: None,
        };
        if ctrl.state.eq_enabled {
            let preamp = ctrl.state.eq_preamp;
            let bands = ctrl.state.eq_bands;
            if let Some(ref mut vlc) = ctrl.vlc {
                vlc.apply_equalizer(true, preamp, &bands);
            }
        }
        ctrl.state.playlists.retain(|p| !p.name.is_empty());
        if let Some(ref v) = ctrl.vlc {
            append_log(
                &ctrl.state,
                "INFO",
                &format!("libVLC {} loaded (hw_accel={})", v.version, v.hw_accel),
            );
        }
        append_log(&ctrl.state, "INFO", "vlc-redesign started");
        ctrl
    }
}

fn to_media_item(e: &MediaEntry) -> MediaItemData {
    let progress = if e.duration_ms > 0 {
        (e.position_ms as f32 / e.duration_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    MediaItemData {
        path: SharedString::from(&e.path),
        name: SharedString::from(&e.name),
        folder: SharedString::from(&e.folder),
        artist: SharedString::from(&e.artist),
        is_folder: e.is_folder,
        is_audio: e.is_audio,
        progress,
        duration_str: if e.duration_ms > 0 {
            SharedString::from(format_time_ms(e.duration_ms))
        } else {
            SharedString::default()
        },
        position_str: SharedString::from(format_time_ms(e.position_ms)),
        watched: e.watched,
    }
}

fn show_toast(ui: &AppWindow, ctrl: &mut Controller, msg: &str) {
    ui.set_toast_text(SharedString::from(msg));
    ctrl.toast_until = Some(Instant::now() + Duration::from_secs(3));
}

fn show_shortcut_osd(ui: &AppWindow, ctrl: &mut Controller, msg: &str) {
    if ctrl.state.show_shortcut_osd {
        show_toast(ui, ctrl, msg);
    }
}

fn sync_toolbar(ui: &AppWindow, ctrl: &Controller) {
    let mut slot_idx = 0i32;
    let rows: Vec<ToolbarItemData> = ALL_TOOLBAR_CONTROLS
        .iter()
        .map(|(id, label)| {
            let enabled = ctrl.state.toolbar_items.iter().any(|t| t == id);
            let slot = if enabled {
                let s = slot_idx;
                slot_idx += 1;
                s
            } else {
                -1
            };
            ToolbarItemData {
                id: SharedString::from(*id),
                label: SharedString::from(*label),
                enabled,
                slot,
            }
        })
        .collect();
    ui.set_toolbar_items(ModelRc::new(VecModel::from(rows)));
}

fn sync_eq_ui(ui: &AppWindow, ctrl: &Controller) {
    ui.set_eq_enabled(ctrl.state.eq_enabled);
    ui.set_eq_preset_index(ctrl.state.eq_preset_index);
    let preset_name = ctrl
        .eq_presets
        .get(ctrl.state.eq_preset_index as usize)
        .cloned()
        .unwrap_or_else(|| "Flat".to_string());
    ui.set_eq_preset_name(SharedString::from(preset_name));
    ui.set_eq_preamp(ctrl.state.eq_preamp);
    let bands: Vec<f32> = ctrl.state.eq_bands.to_vec();
    ui.set_eq_bands(ModelRc::new(VecModel::from(bands)));
}

fn sync_bookmarks_ui(ui: &AppWindow, ctrl: &Controller) {
    let dur = ctrl.current_duration_ms.max(1);
    let rows: Vec<BookmarkItem> = ctrl
        .state
        .bookmarks
        .iter()
        .filter(|b| b.path == ctrl.current_path)
        .map(|b| BookmarkItem {
            time_ms: b.time_ms as i32,
            time_str: SharedString::from(format_time_ms(b.time_ms)),
            label: SharedString::from(&b.label),
            progress: (b.time_ms as f32 / dur as f32).clamp(0.0, 1.0),
        })
        .collect();
    ui.set_bookmarks(ModelRc::new(VecModel::from(rows)));
}

fn sync_tracks_ui(ui: &AppWindow, ctrl: &mut Controller) {
    let Some(ref vlc) = ctrl.vlc else { return };
    let (cur_aud, aud_list) = vlc.audio_tracks();
    let (cur_sub, sub_list) = vlc.subtitle_tracks();

    let aud_pairs: Vec<(i32, String)> = aud_list.iter().map(|t| (t.id, t.name.clone())).collect();
    if aud_pairs != ctrl.cached_aud_tracks {
        ctrl.cached_aud_tracks = aud_pairs;
        ui.set_audio_tracks(ModelRc::new(VecModel::from(
            aud_list
                .into_iter()
                .map(|t| TrackEntry {
                    id: t.id,
                    name: SharedString::from(t.name),
                })
                .collect::<Vec<_>>(),
        )));
    }

    let sub_pairs: Vec<(i32, String)> = sub_list.iter().map(|t| (t.id, t.name.clone())).collect();
    if sub_pairs != ctrl.cached_sub_tracks {
        ctrl.cached_sub_tracks = sub_pairs;
        ui.set_subtitle_tracks(ModelRc::new(VecModel::from(
            sub_list
                .into_iter()
                .map(|t| TrackEntry {
                    id: t.id,
                    name: SharedString::from(t.name),
                })
                .collect::<Vec<_>>(),
        )));
    }

    let in_override = ctrl
        .track_override_until
        .is_some_and(|t| Instant::now() < t);
    if !in_override {
        ui.set_current_audio_track(cur_aud);
        ui.set_current_sub_track(cur_sub);
    }
}

fn sync_queue_ui(ui: &AppWindow, ctrl: &Controller) {
    let items: Vec<MediaItemData> = ctrl.queue.iter().map(to_media_item).collect();
    ui.set_queue_items(ModelRc::new(VecModel::from(items)));
}

fn build_section_entries(ctrl: &Controller, sec: i32) -> (Vec<BreadcrumbItem>, Vec<MediaEntry>, String) {
    let lang_idx = lang_index_of(&ctrl.state.language);
    let mut crumbs = Vec::new();
    let mut entries = Vec::new();
    let mut title;

    match sec {
        0 => {
            let lbl = localized_section_label(0, lang_idx);
            title = lbl.to_string();
            crumbs.push(BreadcrumbItem {
                label: SharedString::from(lbl),
                path: SharedString::default(),
            });
        }
        1 | 2 => {
            let want_audio = sec == 2;
            let root_label = localized_section_label(sec, lang_idx);
            title = root_label.to_string();
            crumbs.push(BreadcrumbItem {
                label: SharedString::from(root_label),
                path: SharedString::default(),
            });

            if let Some(ref dir) = ctrl.current_dir {
                let name = dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(localized_folder_tag(false, lang_idx))
                    .to_string();
                title = name.clone();
                crumbs.push(BreadcrumbItem {
                    label: SharedString::from(name),
                    path: SharedString::from(dir.to_string_lossy().as_ref()),
                });
                entries = list_directory(dir, Some(want_audio), &ctrl.state.recent);
            } else {
                let lib_tag = localized_folder_tag(true, lang_idx);
                for folder in &ctrl.state.media_folders {
                    let p = Path::new(folder);
                    if p.is_dir() && folder_matches_media_kind(p, want_audio) {
                        entries.push(MediaEntry {
                            path: folder.clone(),
                            name: p
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(folder)
                                .to_string(),
                            folder: lib_tag.to_string(),
                            artist: String::new(),
                            is_folder: true,
                            is_audio: false,
                            size_bytes: 0,
                            duration_ms: 0,
                            position_ms: 0,
                            watched: false,
                        });
                    }
                }
                entries.extend(collect_media_from_roots(
                    &ctrl.state.media_folders,
                    want_audio,
                    &ctrl.state.recent,
                    240,
                ));
            }
        }
        3 => {
            let lbl = localized_section_label(3, lang_idx);
            title = lbl.to_string();
            crumbs.push(BreadcrumbItem {
                label: SharedString::from(lbl),
                path: SharedString::default(),
            });
            entries = ctrl
                .state
                .recent
                .iter()
                .filter(|e| e.path.contains("://"))
                .cloned()
                .collect();
        }
        4 => {
            let lbl = localized_section_label(4, lang_idx);
            title = lbl.to_string();
            crumbs.push(BreadcrumbItem {
                label: SharedString::from(lbl),
                path: SharedString::default(),
            });
            if let Some(pl) = ctrl
                .state
                .playlists
                .iter()
                .find(|p| p.id == ctrl.selected_playlist_id)
            {
                title = pl.name.clone();
                crumbs.push(BreadcrumbItem {
                    label: SharedString::from(&pl.name),
                    path: SharedString::from(&pl.id),
                });
                for path_str in &pl.items {
                    let p = Path::new(path_str);
                    let is_audio = is_media_path(p).unwrap_or(false);
                    let cached = ctrl.state.recent.iter().find(|r| r.path == *path_str);
                    entries.push(MediaEntry {
                        path: path_str.clone(),
                        name: cached.map(|c| c.name.clone()).unwrap_or_else(|| {
                            p.file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(path_str)
                                .to_string()
                        }),
                        folder: pl.name.clone(),
                        artist: cached.map(|c| c.artist.clone()).unwrap_or_default(),
                        is_folder: false,
                        is_audio,
                        size_bytes: 0,
                        duration_ms: cached.map(|c| c.duration_ms).unwrap_or(0),
                        position_ms: cached.map(|c| c.position_ms).unwrap_or(0),
                        watched: cached.map(|c| c.watched).unwrap_or(false),
                    });
                }
            }
        }
        _ => {
            let lbl = localized_section_label(5, lang_idx);
            title = lbl.to_string();
            crumbs.push(BreadcrumbItem {
                label: SharedString::from(lbl),
                path: SharedString::default(),
            });
            entries = ctrl.state.recent.clone();
        }
    }

    if !ctrl.search_query.trim().is_empty() {
        let q = ctrl.search_query.to_lowercase();
        entries.retain(|e| {
            e.name.to_lowercase().contains(&q)
                || e.folder.to_lowercase().contains(&q)
                || e.artist.to_lowercase().contains(&q)
        });
    }
    sort_entries(&mut entries, ctrl.sort_mode);
    (crumbs, entries, title)
}

fn sync_library_views(ui: &AppWindow, ctrl: &Controller) {
    ui.set_active_section(ctrl.section);
    ui.set_can_go_back(!ctrl.back_stack.is_empty());
    ui.set_can_go_forward(!ctrl.fwd_stack.is_empty());
    ui.set_compact_can_back(!ctrl.back_stack.is_empty());
    ui.set_sort_mode(ctrl.sort_mode);

    let mf: Vec<SharedString> = ctrl
        .state
        .media_folders
        .iter()
        .map(SharedString::from)
        .collect();
    ui.set_media_folders(ModelRc::new(VecModel::from(mf)));

    let pl_models: Vec<PlaylistItemData> = ctrl
        .state
        .playlists
        .iter()
        .map(|p| PlaylistItemData {
            id: SharedString::from(&p.id),
            name: SharedString::from(&p.name),
            count: p.items.len() as i32,
        })
        .collect();
    ui.set_playlists(ModelRc::new(VecModel::from(pl_models)));
    ui.set_selected_playlist_id(SharedString::from(&ctrl.selected_playlist_id));

    let mut cw: Vec<MediaEntry> = ctrl
        .state
        .recent
        .iter()
        .filter(|e| !e.is_audio)
        .cloned()
        .collect();
    if cw.len() < 4 {
        for item in collect_media_from_roots(&ctrl.state.media_folders, false, &ctrl.state.recent, 8) {
            if !cw.iter().any(|x| x.path == item.path) {
                cw.push(item);
            }
        }
    }
    ui.set_continue_watching(ModelRc::new(VecModel::from(
        cw.iter().take(4).map(to_media_item).collect::<Vec<_>>(),
    )));

    let mut la: Vec<MediaEntry> = ctrl
        .state
        .recent
        .iter()
        .filter(|e| e.is_audio)
        .cloned()
        .collect();
    if la.len() < 5 {
        for item in collect_media_from_roots(&ctrl.state.media_folders, true, &ctrl.state.recent, 8) {
            if !la.iter().any(|x| x.path == item.path) {
                la.push(item);
            }
        }
    }
    ui.set_listen_again(ModelRc::new(VecModel::from(
        la.iter().take(5).map(to_media_item).collect::<Vec<_>>(),
    )));

    let lang_idx = lang_index_of(&ctrl.state.language);
    let folder_tag = localized_folder_tag(false, lang_idx);
    let freq: Vec<MediaItemData> = ctrl
        .state
        .frequent_folders
        .iter()
        .filter(|p| Path::new(p).is_dir())
        .take(4)
        .map(|p| {
            let name = Path::new(p)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(p)
                .to_string();
            MediaItemData {
                path: SharedString::from(p),
                name: SharedString::from(name),
                folder: SharedString::from(folder_tag),
                artist: SharedString::default(),
                is_folder: true,
                is_audio: false,
                progress: 0.0,
                duration_str: SharedString::default(),
                position_str: SharedString::default(),
                watched: false,
            }
        })
        .collect();
    ui.set_frequent_folders(ModelRc::new(VecModel::from(freq)));

    let (crumbs, entries, title) = build_section_entries(ctrl, ctrl.section);
    let models: Vec<MediaItemData> = entries.iter().map(to_media_item).collect();
    let row_count = models.len().div_ceil(4) as i32;
    let rows: Vec<i32> = (0..row_count).collect();
    ui.set_browser_grid_rows(ModelRc::new(VecModel::from(rows)));
    ui.set_breadcrumbs(ModelRc::new(VecModel::from(crumbs)));
    ui.set_browser_items(ModelRc::new(VecModel::from(models.clone())));
    ui.set_compact_items(ModelRc::new(VecModel::from(models)));
    ui.set_compact_title(SharedString::from(title));
}

fn play_entry(ui: &AppWindow, ctrl: &mut Controller, entry: &MediaEntry, update_queue: bool) {
    ctrl.ended_handled = false;
    if update_queue {
        ctrl.queue = vec![entry.clone()];
        ctrl.queue_idx = 0;
        ctrl.shuffle_played = vec![0];
        sync_queue_ui(ui, ctrl);
    } else if !ctrl.shuffle_played.contains(&ctrl.queue_idx) {
        ctrl.shuffle_played.push(ctrl.queue_idx);
    }

    let is_url = entry.path.contains("://");
    let path_str = entry.path.clone();
    let auto_fuzzy = sub_autodetect_fuzzy_of(&ctrl.state.sub_autodetect);
    let emb_bold = ctrl.state.embedded_sub_format;
    let sub_style = sub_style_from_state(&ctrl.state);
    let aud_delay = ctrl.state.audio_delay_ms;
    let sub_delay = ctrl.state.subtitle_delay_ms;

    // Check if we have saved resume progress before recording new playback
    let prev_resume = ctrl
        .state
        .recent
        .iter()
        .find(|r| r.path == path_str && r.position_ms > 5_000 && !r.watched)
        .map(|r| r.position_ms);

    if let Some(ref mut vlc) = ctrl.vlc {
        vlc.sub_autodetect_fuzzy = auto_fuzzy;
        vlc.embedded_sub_format = emb_bold;
        vlc.sub_style = sub_style;
        if !vlc.using_hwnd {
            let vhwnd = win32_frame::ensure_video_hwnd(ui.window());
            if vhwnd != 0 {
                vlc.attach_hwnd(vhwnd);
                ui.set_using_native_hwnd(true);
            }
        }
        let res = if is_url {
            vlc.open_url(&path_str)
                .map(|_| (entry.name.clone(), entry.artist.clone(), 0))
        } else {
            vlc.open_path(Path::new(&path_str))
        };

        match res {
            Ok((title, artist, dur_ms)) => {
                ctrl.current_path = path_str.clone();
                ctrl.current_duration_ms = dur_ms;
                ctrl.tracks_synced_for.clear();
                ctrl.cached_aud_tracks.clear();
                ctrl.cached_sub_tracks.clear();
                ctrl.manual_sub_files.clear();
                ctrl.sub_reload_at = None;
                ctrl.pending_track_restore = None;
                ctrl.track_override_until = None;
                let folder = if is_url {
                    "Network".to_string()
                } else {
                    Path::new(&path_str)
                        .parent()
                        .and_then(|d| d.file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("Media")
                        .to_string()
                };

                ctrl.state
                    .record_playback(&path_str, &title, &artist, entry.is_audio, 0, dur_ms);
                ctrl.state.save();
                append_log(&ctrl.state, "INFO", &format!("Playing: {path_str}"));

                ui.set_has_active_media(true);
                ui.set_has_frame(false);
                ui.set_is_playing(true);
                ui.set_is_recording(false);
                ui.set_is_audio(entry.is_audio);
                ui.set_current_media_path(SharedString::from(&path_str));
                ui.set_media_title(SharedString::from(&title));
                ui.set_media_folder(SharedString::from(&folder));
                ui.set_media_artist(SharedString::from(&artist));
                ui.set_progress(0.0);
                ui.set_current_time_str(SharedString::from("00:00:00"));
                ui.set_total_time_str(SharedString::from(format_time_ms(dur_ms)));
                ui.set_total_duration_ms(dur_ms.clamp(0, i32::MAX as i64) as i32);
                ui.set_in_player(true);

                let rate = ctrl.state.default_rate.clamp(0.25, 3.0);
                vlc.set_rate(rate);
                ui.set_playback_rate(rate);
                vlc.set_crop(&ctrl.state.default_crop);
                vlc.set_aspect_ratio(&ctrl.state.default_aspect);
                vlc.set_audio_delay_ms(aud_delay);
                vlc.set_subtitle_delay_ms(sub_delay);
                ui.set_active_crop(SharedString::from(&ctrl.state.default_crop));
                ui.set_active_aspect(SharedString::from(&ctrl.state.default_aspect));

                if ctrl.state.auto_resume {
                    if let Some(resume_ms) = prev_resume {
                        ctrl.resume_offer_ms = Some(resume_ms);
                        ctrl.resume_until = Some(Instant::now() + Duration::from_secs(8));
                        ui.set_resume_time_str(SharedString::from(format_time_ms(resume_ms)));
                        ui.set_show_resume_prompt(true);
                    } else {
                        ctrl.resume_offer_ms = None;
                        ctrl.resume_until = None;
                        ui.set_show_resume_prompt(false);
                    }
                } else {
                    ctrl.resume_offer_ms = None;
                    ctrl.resume_until = None;
                    ui.set_show_resume_prompt(false);
                }

                let vol = (ui.get_volume() * 100.0).round() as i32;
                vlc.set_volume(vol);
                vlc.set_mute(ui.get_muted());

                sync_bookmarks_ui(ui, ctrl);
                sync_library_views(ui, ctrl);
                sync_tracks_ui(ui, ctrl);
                ui.window().request_redraw();
            }
            Err(err) => {
                append_log(&ctrl.state, "ERROR", &err);
                show_toast(ui, ctrl, &err);
            }
        }
    } else {
        show_toast(ui, ctrl, "libvlc.dll not loaded — install VLC or set VLC_LIB_DIR");
    }
}

fn execute_confirm_action(ui: &AppWindow, c: &mut Controller, action: &str) {
    match action {
        "clear-history" => {
            c.state.recent.clear();
            c.state.save();
            sync_library_views(ui, c);
            append_log(&c.state, "INFO", "Recent playback history cleared");
            show_toast(ui, c, "Cleared recent playback history");
        }
        "clear-bookmarks" => {
            c.state.bookmarks.clear();
            c.state.save();
            sync_bookmarks_ui(ui, c);
            append_log(&c.state, "INFO", "Bookmarks cleared");
            show_toast(ui, c, "Cleared all bookmarks");
        }
        "clear-network" => {
            c.state.recent.retain(|e| !e.path.contains("://"));
            c.state.save();
            sync_library_views(ui, c);
            append_log(&c.state, "INFO", "Network stream history cleared");
            show_toast(ui, c, "Cleared network stream history");
        }
        "quit" => {
            c.toolbar_backup = None;
            c.state.save();
            let _ = ui.window().hide();
        }
        _ => {}
    }
}

fn push_nav(ctrl: &mut Controller, next_section: i32, next_dir: Option<PathBuf>) {
    ctrl.back_stack
        .push((ctrl.section, ctrl.current_dir.clone()));
    ctrl.fwd_stack.clear();
    ctrl.section = next_section;
    ctrl.current_dir = next_dir;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShortcutAction {
    Escape,
    OpenFiles,
    OpenFolder,
    OpenNetwork,
    OpenSettings,
    QuitApp,
    AddBookmark,
    ToggleHideUiCtrl,
    TogglePlay,
    SeekBack10,
    SeekFwd10,
    VolUp,
    VolDown,
    ToggleFullscreen,
    ToggleMute,
    StopPlayback,
    NextTrack,
    PrevTrack,
    ToggleHideUiKey,
    SpeedDown,
    SpeedUp,
}

fn map_shortcut(
    key_char: Option<&str>,
    named: Option<winit::keyboard::NamedKey>,
    ctrl_held: bool,
    alt_held: bool,
    modal_open: bool,
    menu_open: bool,
    input_focused: bool,
) -> Option<ShortcutAction> {
    use winit::keyboard::NamedKey;

    if alt_held {
        return None;
    }

    if named == Some(NamedKey::Escape) {
        return Some(ShortcutAction::Escape);
    }

    if modal_open || menu_open {
        return None;
    }

    if ctrl_held {
        if let Some(ch) = key_char {
            let lower = ch.to_ascii_lowercase();
            return match lower.as_str() {
                "o" | "\u{000f}" => Some(ShortcutAction::OpenFiles),
                "f" | "\u{0006}" => Some(ShortcutAction::OpenFolder),
                "n" | "\u{000e}" => Some(ShortcutAction::OpenNetwork),
                "p" | "\u{0010}" => Some(ShortcutAction::OpenSettings),
                "q" | "\u{0011}" => Some(ShortcutAction::QuitApp),
                "b" | "\u{0002}" => Some(ShortcutAction::AddBookmark),
                "\\" | "|" | "\u{001c}" => Some(ShortcutAction::ToggleHideUiCtrl),
                _ => None,
            };
        }
        return None;
    }

    if input_focused {
        return None;
    }

    match named {
        Some(NamedKey::Space) => return Some(ShortcutAction::TogglePlay),
        Some(NamedKey::ArrowLeft) => return Some(ShortcutAction::SeekBack10),
        Some(NamedKey::ArrowRight) => return Some(ShortcutAction::SeekFwd10),
        Some(NamedKey::ArrowUp) => return Some(ShortcutAction::VolUp),
        Some(NamedKey::ArrowDown) => return Some(ShortcutAction::VolDown),
        _ => {}
    }

    if let Some(ch) = key_char {
        match ch.to_ascii_lowercase().as_str() {
            " " => return Some(ShortcutAction::TogglePlay),
            "f" => return Some(ShortcutAction::ToggleFullscreen),
            "m" => return Some(ShortcutAction::ToggleMute),
            "s" => return Some(ShortcutAction::StopPlayback),
            "n" => return Some(ShortcutAction::NextTrack),
            "p" => return Some(ShortcutAction::PrevTrack),
            "i" => return Some(ShortcutAction::ToggleHideUiKey),
            "[" => return Some(ShortcutAction::SpeedDown),
            "]" => return Some(ShortcutAction::SpeedUp),
            _ => {}
        }
    }

    None
}

fn shortcut_ignores_repeat(act: ShortcutAction) -> bool {
    matches!(
        act,
        ShortcutAction::ToggleFullscreen
            | ShortcutAction::TogglePlay
            | ShortcutAction::ToggleMute
            | ShortcutAction::ToggleHideUiCtrl
            | ShortcutAction::ToggleHideUiKey
    )
}

fn apply_fullscreen_state(ui: &AppWindow, next: bool) {
    if ui.window().is_fullscreen() == next {
        win32_frame::set_fullscreen_hint(next);
        return;
    }
    win32_frame::set_fullscreen_hint(next);
    ui.set_fs_hover_top(false);
    ui.set_fs_hover_bottom(false);
    ui.window().set_fullscreen(next);
    if !next {
        win32_frame::reapply_window_frame_after_exit_fullscreen();
        if !EXIT_FS_REAPPLY_PENDING.swap(true, AtomicOrdering::AcqRel)
            && slint::invoke_from_event_loop(|| {
                EXIT_FS_REAPPLY_PENDING.store(false, AtomicOrdering::Release);
                win32_frame::reapply_window_frame_after_exit_fullscreen();
            })
            .is_err()
        {
            EXIT_FS_REAPPLY_PENDING.store(false, AtomicOrdering::Release);
        }
    }
}

fn dispatch_shortcut(ui: &AppWindow, act: ShortcutAction) {
    match act {
        ShortcutAction::Escape => {
            let m = ui.get_active_modal();
            if m >= 0 && m != 5 {
                if m == 0 {
                    ui.invoke_save_settings();
                } else if m == 1 {
                    ui.invoke_cancel_customize_toolbar();
                }
                if m == 7 {
                    let ret = ui.get_confirm_return_modal();
                    ui.set_confirm_return_modal(-1);
                    ui.set_active_modal(ret);
                } else if m == 1 || m == 4 {
                    let ret = ui.get_modal_return_modal();
                    ui.set_modal_return_modal(-1);
                    ui.set_active_modal(ret);
                } else {
                    ui.set_modal_return_modal(-1);
                    ui.set_active_modal(-1);
                }
                ui.invoke_focus_main();
            } else if ui.get_show_top_menu() || ui.get_show_context_menu() {
                ui.set_show_top_menu(false);
                ui.set_show_context_menu(false);
                ui.invoke_focus_main();
            } else if ui.get_hide_ui() {
                ui.set_hide_ui(false);
            } else if ui.window().is_fullscreen() {
                apply_fullscreen_state(ui, false);
            } else if ui.get_text_input_focused() {
                ui.invoke_focus_main();
            }
        }
        ShortcutAction::OpenFiles => ui.invoke_open_files(),
        ShortcutAction::OpenFolder => ui.invoke_open_folder(),
        ShortcutAction::OpenNetwork => {
            ui.set_modal_return_modal(-1);
            ui.set_active_modal(2);
        }
        ShortcutAction::OpenSettings => {
            ui.set_modal_return_modal(-1);
            ui.set_settings_category(0);
            ui.set_active_modal(0);
        }
        ShortcutAction::QuitApp => ui.invoke_request_quit(),
        ShortcutAction::AddBookmark => ui.invoke_add_bookmark(),
        ShortcutAction::ToggleHideUiCtrl => {
            let next = !ui.get_hide_ui();
            ui.set_hide_ui(next);
            ui.invoke_show_osd(SharedString::from(if next {
                "Ctrl + \\  •  UI Hidden"
            } else {
                "Ctrl + \\  •  UI Shown"
            }));
        }
        ShortcutAction::TogglePlay => ui.invoke_toggle_play(),
        ShortcutAction::SeekBack10 => {
            let s = ui.get_skip_interval_sec().max(1);
            ui.invoke_skip_seconds(-s);
            ui.invoke_show_osd(SharedString::from(format!("←  •  -{s}s")));
        }
        ShortcutAction::SeekFwd10 => {
            let s = ui.get_skip_interval_sec().max(1);
            ui.invoke_skip_seconds(s);
            ui.invoke_show_osd(SharedString::from(format!("→  •  +{s}s")));
        }
        ShortcutAction::VolUp => {
            let step = (ui.get_wheel_volume_step().max(1) as f32) / 100.0;
            ui.invoke_step_volume(step);
        }
        ShortcutAction::VolDown => {
            let step = (ui.get_wheel_volume_step().max(1) as f32) / 100.0;
            ui.invoke_step_volume(-step);
        }
        ShortcutAction::ToggleFullscreen => {
            let next = !ui.window().is_fullscreen();
            apply_fullscreen_state(ui, next);
            ui.invoke_show_osd(SharedString::from(if next {
                "F  •  Fullscreen"
            } else {
                "F  •  Windowed"
            }));
        }
        ShortcutAction::ToggleMute => ui.invoke_toggle_mute(),
        ShortcutAction::StopPlayback => {
            ui.invoke_stop_playback();
            ui.invoke_show_osd(SharedString::from("S  •  Stopped"));
        }
        ShortcutAction::NextTrack => {
            ui.invoke_next_item();
            ui.invoke_show_osd(SharedString::from("N  •  Next Track"));
        }
        ShortcutAction::PrevTrack => {
            ui.invoke_prev_item();
            ui.invoke_show_osd(SharedString::from("P  •  Previous Track"));
        }
        ShortcutAction::ToggleHideUiKey => {
            let next = !ui.get_hide_ui();
            ui.set_hide_ui(next);
            ui.invoke_show_osd(SharedString::from(if next {
                "I  •  UI Hidden"
            } else {
                "I  •  UI Shown"
            }));
        }
        ShortcutAction::SpeedDown => ui.invoke_step_rate(-0.25),
        ShortcutAction::SpeedUp => ui.invoke_step_rate(0.25),
    }
}

fn snapped_bar_metrics(sf: f32) -> (i32, i32, f32, f32, f32) {
    let sf = sf.max(0.5);
    let top_phys = (38.0 * sf).ceil() as i32;
    let bot_phys = (54.0 * sf).ceil() as i32;
    (
        top_phys,
        bot_phys,
        top_phys as f32 / sf,
        bot_phys as f32 / sf,
        1.0 / sf,
    )
}

fn sync_bar_heights(ui: &AppWindow) {
    let sf = ui.window().scale_factor().max(0.5);
    let bits = sf.to_bits();
    if LAST_BAR_SCALE_BITS.load(AtomicOrdering::Acquire) == bits {
        return;
    }
    LAST_BAR_SCALE_BITS.store(bits, AtomicOrdering::Release);
    let (_, _, top_h, bot_h, hairline_h) = snapped_bar_metrics(sf);
    ui.set_top_bar_h(top_h);
    ui.set_bottom_bar_h(bot_h);
    ui.set_hairline_h(hairline_h);
}

fn queue_coalesced_redraw(ui_weak: &slint::Weak<AppWindow>) {
    if !CUTOUT_REDRAW_QUEUED.swap(true, AtomicOrdering::AcqRel) {
        let ui_weak2 = ui_weak.clone();
        if slint::invoke_from_event_loop(move || {
            CUTOUT_REDRAW_QUEUED.store(false, AtomicOrdering::Release);
            if let Some(ui) = ui_weak2.upgrade() {
                ui.window().request_redraw();
            }
        })
        .is_err()
        {
            CUTOUT_REDRAW_QUEUED.store(false, AtomicOrdering::Release);
        }
    }
}

fn snapshot_native_video_geometry(ui: &AppWindow) -> Option<win32_frame::VideoGeomSnapshot> {
    if !ui.get_using_native_hwnd() {
        return None;
    }
    let is_fs = ui.window().is_fullscreen();
    let sf = ui.window().scale_factor().max(0.5);
    let (top_phys, bot_phys, top_bar_h, _, _) = snapped_bar_metrics(sf);
    let visible = ui.get_native_video_visible();
    let vx = ui.get_native_video_x();
    let vy = ui.get_native_video_y();
    let vw = ui.get_native_video_w();
    let vh = ui.get_native_video_h();

    let px = (vx * sf).round() as i32;
    let py = (vy * sf).round() as i32;
    let pw = (vw * sf).round() as i32;
    let ph = (vh * sf).round() as i32;
    let radius = (ui.get_native_video_radius() * sf).round() as i32;

    let win_pw = ui.window().size().width as i32;
    let win_ph = ui.window().size().height as i32;
    let win_w = win_pw as f32 / sf;
    let win_h = win_ph as f32 / sf;
    let modal_open = ui.get_active_modal() >= 0;
    let top_menu_open = ui.get_show_top_menu();
    let ctx_menu_open = ui.get_show_context_menu();

    let mut cutouts = Vec::new();
    let to_cutout = |lx: f32, ly: f32, lw: f32, lh: f32, lr: f32, tag: u8| {
        (
            (lx * sf).floor() as i32,
            (ly * sf).floor() as i32,
            (lw * sf).ceil() as i32,
            (lh * sf).ceil() as i32,
            (lr * sf).round() as i32,
            tag,
        )
    };

    if top_menu_open {
        let mh = (win_h - 54.0).clamp(60.0, 346.0);
        cutouts.push(to_cutout(42.0, 42.0, 288.0, mh, 10.0, 1));
    }
    if ctx_menu_open {
        let mh = (win_h - if ui.get_show_top_bar() { top_bar_h + 18.0 } else { 24.0 }).clamp(60.0, 564.0);
        cutouts.push(to_cutout(ui.get_context_menu_x(), ui.get_context_menu_y(), 256.0, mh, 10.0, 2));
    }
    if is_fs && ui.get_in_player() && !ui.get_hide_ui() && !modal_open {
        if ui.get_show_top_bar() {
            cutouts.push((0, 0, win_pw, top_phys, 0, 3));
        }
        if ui.get_show_bottom_bar() {
            cutouts.push((px, py + ph - bot_phys, pw, bot_phys, 0, 4));
        }
    }
    if ui.get_in_player() && ui.get_show_resume_prompt() && !ui.get_hide_ui() && !modal_open {
        let ry_off = if is_fs && ui.get_show_top_bar() { top_bar_h + 12.0 } else { 16.0 };
        let rw = ui.get_resume_pill_w();
        cutouts.push(to_cutout(vx + (vw - rw) / 2.0, vy + ry_off, rw, 38.0, 9.0, 5));
    }
    if ui.get_in_player() && ui.get_hide_ui() && !modal_open {
        let sw = ui.get_show_ui_pill_w().max(120.0);
        cutouts.push(to_cutout(vx + vw - sw - 16.0, vy + 16.0, sw, 30.0, 6.0, 8));
    }
    if !ui.get_toast_text().is_empty() && !modal_open {
        let tw = ui.get_toast_pill_w();
        cutouts.push(to_cutout((win_w - tw) / 2.0, win_h - 98.0, tw, 32.0, 8.0, 6));
    }
    if ui.get_seek_hover_active() && !modal_open {
        cutouts.push(to_cutout(ui.get_seek_hover_x(), ui.get_seek_hover_y(), 74.0, 26.0, 5.0, 7));
    }

    Some(win32_frame::VideoGeomSnapshot {
        visible,
        x: px,
        y: py,
        w: pw,
        h: ph,
        radius,
        cutouts,
    })
}

fn sync_native_video_geometry(ui: &AppWindow, allow_new_visuals: bool) {
    win32_frame::set_fullscreen_hint(ui.window().is_fullscreen());
    let Some(snap) = snapshot_native_video_geometry(ui) else {
        return;
    };
    let exposed = win32_frame::sync_video_surface_phased(&snap, allow_new_visuals);
    if exposed {
        queue_coalesced_redraw(&ui.as_weak());
    }
}

fn main() {
    let controller = Controller::new();
    let sys_is_light = win32_frame::system_prefers_light();
    let initial_is_light = controller.state.theme_mode == 1
        || (controller.state.theme_mode == 2 && sys_is_light);
    win32_frame::init_winit_backend(initial_is_light);

    let ui = AppWindow::new().expect("Failed to create AppWindow");
    let ctrl = Rc::new(RefCell::new(controller));

    {
        let ui_weak = ui.as_weak();
        let ui_weak_hwnd = ui.as_weak();
        let ui_weak_ptr = ui.as_weak();
        let ui_weak_pre = ui.as_weak();
        let ctrl_hwnd = Rc::clone(&ctrl);
        win32_frame::attach_window_fix(
            ui.window(),
            initial_is_light,
            move |vhwnd| {
                let mut c = ctrl_hwnd.borrow_mut();
                if let Some(ref mut vlc) = c.vlc {
                    vlc.attach_hwnd(vhwnd);
                }
                if let Some(ui) = ui_weak_hwnd.upgrade() {
                    ui.set_using_native_hwnd(true);
                }
            },
            move |key_ev, mods| {
                let Some(ui) = ui_weak.upgrade() else {
                    return EventResult::Propagate;
                };
                #[cfg(target_os = "windows")]
                let key = key_ev.key_without_modifiers();
                #[cfg(not(target_os = "windows"))]
                let key = key_ev.logical_key.clone();

                let (key_char, named) = match &key {
                    winit::keyboard::Key::Character(s) => (Some(s.as_str()), None),
                    winit::keyboard::Key::Named(n) => (None, Some(*n)),
                    _ => (None, None),
                };

                let modal_open = ui.get_active_modal() >= 0;
                let menu_open = ui.get_show_top_menu() || ui.get_show_context_menu();
                let input_focused = ui.get_text_input_focused();
                if let Some(act) = map_shortcut(
                    key_char,
                    named,
                    mods.control_key(),
                    mods.alt_key(),
                    modal_open,
                    menu_open,
                    input_focused,
                ) {
                    if key_ev.repeat && shortcut_ignores_repeat(act) {
                        return EventResult::PreventDefault;
                    }
                    let ui_weak2 = ui.as_weak();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_weak2.upgrade() {
                            dispatch_shortcut(&ui, act);
                        }
                    });
                    return EventResult::PreventDefault;
                }
                EventResult::Propagate
            },
            move |pos, phys_sz, sf, left_down| {
                let Some(ui) = ui_weak_ptr.upgrade() else {
                    return;
                };
                let fs_player =
                    ui.window().is_fullscreen() && ui.get_in_player() && !ui.get_hide_ui();
                let cur_top = ui.get_fs_hover_top();
                let cur_bot = ui.get_fs_hover_bottom();
                if !fs_player {
                    if cur_top || cur_bot {
                        let ui_weak2 = ui.as_weak();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = ui_weak2.upgrade() {
                                ui.set_fs_hover_top(false);
                                ui.set_fs_hover_bottom(false);
                            }
                        });
                    }
                    return;
                }
                let win_h = (phys_sz.1 as f32) / (sf as f32).max(0.5);
                let cursor_y = pos.map(|(_, y)| y as f32);
                let (next_top, next_bot) = update_fullscreen_hover_hysteresis(
                    cur_top, cur_bot, cursor_y, win_h, left_down,
                );
                if (next_top, next_bot) != (cur_top, cur_bot) {
                    let ui_weak2 = ui.as_weak();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_weak2.upgrade() {
                            ui.set_fs_hover_top(next_top);
                            ui.set_fs_hover_bottom(next_bot);
                        }
                    });
                }
            },
            move || {
                if let Some(ui) = ui_weak_pre.upgrade() {
                    sync_bar_heights(&ui);
                    sync_native_video_geometry(&ui, false);
                }
            },
        );
    }

    let _ = ui.show();
    sync_bar_heights(&ui);
    {
        let ui_weak_render = ui.as_weak();
        let frame_snapshot = Rc::new(RefCell::new(None::<win32_frame::VideoGeomSnapshot>));
        let _ = ui.window().set_rendering_notifier(move |state, _| match state {
            slint::RenderingState::BeforeRendering => {
                HAS_RENDERING_NOTIFIER.store(true, AtomicOrdering::Release);
                if let Some(ui) = ui_weak_render.upgrade() {
                    *frame_snapshot.borrow_mut() = snapshot_native_video_geometry(&ui);
                } else {
                    *frame_snapshot.borrow_mut() = None;
                }
            }
            slint::RenderingState::AfterRendering => {
                HAS_RENDERING_NOTIFIER.store(true, AtomicOrdering::Release);
                let Some(snap) = frame_snapshot.borrow_mut().take() else {
                    return;
                };
                match win32_frame::try_apply_cutouts_sync(&snap) {
                    win32_frame::AfterRenderSyncResult::Applied { exposed_cutouts } => {
                        if exposed_cutouts {
                            queue_coalesced_redraw(&ui_weak_render);
                        }
                    }
                    win32_frame::AfterRenderSyncResult::NeedsDeferredGeometry => {
                        if let Ok(mut pending) = DEFERRED_SNAPSHOT.lock() {
                            *pending = Some(snap);
                        }
                        if !SYNC_PENDING.swap(true, AtomicOrdering::AcqRel) {
                            let ui_weak2 = ui_weak_render.clone();
                            if slint::invoke_from_event_loop(move || {
                                SYNC_PENDING.store(false, AtomicOrdering::Release);
                                let next = DEFERRED_SNAPSHOT.lock().ok().and_then(|mut g| g.take());
                                if let Some(snap) = next {
                                    if win32_frame::apply_video_surface_snapshot(&snap) {
                                        queue_coalesced_redraw(&ui_weak2);
                                    }
                                }
                            })
                            .is_err()
                            {
                                SYNC_PENDING.store(false, AtomicOrdering::Release);
                            }
                        }
                    }
                }
            }
            _ => {}
        });
    }
    {
        let vhwnd = win32_frame::ensure_video_hwnd(ui.window());
        if vhwnd != 0 {
            let mut c = ctrl.borrow_mut();
            if let Some(ref mut vlc) = c.vlc {
                vlc.attach_hwnd(vhwnd);
            }
            ui.set_using_native_hwnd(true);
        }
    }

    {
        let mut c = ctrl.borrow_mut();
        let theme = Theme::get(&ui);
        theme.set_system_is_light(sys_is_light);
        theme.set_mode(c.state.theme_mode);
        theme.set_accent_index(c.state.accent_index);
        Strings::get(&ui).set_lang_index(lang_index_of(&c.state.language));

        ui.set_confirm_dialogs(c.state.confirm_dialogs);
        ui.set_auto_updates(c.state.auto_updates);
        ui.set_developer_mode(c.state.developer_mode);
        ui.set_save_log(c.state.save_log);
        ui.set_log_level(SharedString::from(&c.state.log_level));
        ui.set_show_shortcut_osd(c.state.show_shortcut_osd);
        sync_sub_style_ui(&ui, &c.state);
        ui.set_sub_autodetect(SharedString::from(&c.state.sub_autodetect));
        ui.set_audio_delay_ms(c.state.audio_delay_ms.clamp(i32::MIN as i64, i32::MAX as i64) as i32);
        ui.set_sub_delay_ms(c.state.subtitle_delay_ms.clamp(i32::MIN as i64, i32::MAX as i64) as i32);
        ui.set_language(SharedString::from(&c.state.language));
        ui.set_save_history(c.state.save_history);
        ui.set_start_in_player(c.state.start_in_player);
        ui.set_default_miniplayer_floating(c.state.default_miniplayer_floating);
        ui.set_miniplayer_floating(c.state.default_miniplayer_floating);
        ui.set_wheel_volume_step(c.state.wheel_volume_step);
        ui.set_skip_interval_sec(c.state.skip_interval_sec);
        ui.set_default_rate(c.state.default_rate);
        ui.set_playback_rate(c.state.default_rate);
        ui.set_auto_resume(c.state.auto_resume);
        ui.set_default_repeat(c.state.default_repeat);
        ui.set_repeat_enabled(c.state.default_repeat);
        ui.set_default_shuffle(c.state.default_shuffle);
        ui.set_shuffle_enabled(c.state.default_shuffle);
        ui.set_default_crop(SharedString::from(&c.state.default_crop));
        ui.set_default_aspect(SharedString::from(&c.state.default_aspect));
        ui.set_hw_accel(c.state.hw_accel);
        ui.set_network_caching_ms(c.state.network_caching_ms as i32);
        ui.set_file_caching_ms(c.state.file_caching_ms as i32);
        ui.set_output_dir(SharedString::from(&c.state.output_dir));
        ui.set_log_file_path(SharedString::from(
            default_log_path().to_string_lossy().as_ref(),
        ));
        ui.set_state_file_path_str(SharedString::from(
            state_file_path().to_string_lossy().as_ref(),
        ));
        ui.set_settings_cat_visible(ModelRc::new(VecModel::from(compute_settings_cat_visible(""))));
        ui.set_onboarding_folder(SharedString::from(
            c.state
                .media_folders
                .first()
                .cloned()
                .unwrap_or_else(default_videos_display),
        ));

        match &c.vlc {
            Some(v) => {
                let loc = v
                    .dll_dir
                    .as_ref()
                    .map(|d| format!(" ({})", d.display()))
                    .unwrap_or_default();
                ui.set_vlc_version(SharedString::from(format!("libVLC {}{loc}", v.version)));
                ui.set_plugin_count(v.plugin_count as i32);
                ui.set_vlc_status(SharedString::from(format!(
                    "Engine ready (libVLC {}) — Open any video, audio file, folder, or stream URL",
                    v.version
                )));
            }
            None => {
                ui.set_vlc_version(SharedString::from("libVLC not found"));
                ui.set_plugin_count(0);
                ui.set_vlc_status(SharedString::from(
                    "Could not find libvlc.dll (check C:\\Program Files\\VideoLAN\\VLC or VLC_LIB_DIR)",
                ));
            }
        }

        sync_toolbar(&ui, &c);
        sync_eq_ui(&ui, &c);
        sync_library_views(&ui, &c);

        let cli_arg = std::env::args().nth(1);
        if let Some(arg) = cli_arg {
            let p = PathBuf::from(&arg);
            let is_audio = is_media_path(&p).unwrap_or(false);
            let entry = MediaEntry {
                path: arg.clone(),
                name: p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&arg)
                    .to_string(),
                folder: "Open".to_string(),
                artist: String::new(),
                is_folder: false,
                is_audio,
                size_bytes: 0,
                duration_ms: 0,
                position_ms: 0,
                watched: false,
            };
            c.state.onboarding_done = true;
            let ui_weak = ui.as_weak();
            let ctrl_cli = Rc::clone(&ctrl);
            Timer::single_shot(Duration::from_millis(60), move || {
                if let Some(ui) = ui_weak.upgrade() {
                    let mut c = ctrl_cli.borrow_mut();
                    play_entry(&ui, &mut c, &entry, true);
                    sync_native_video_geometry(&ui, true);
                }
            });
        } else if !c.state.onboarding_done {
            ui.set_in_player(false);
            ui.set_active_modal(5);
        } else {
            ui.set_in_player(c.state.start_in_player);
        }
    }

    ui.on_is_valid_stream_url(|u| is_valid_stream_url(u.as_str()));
    ui.on_is_nonblank_text(|s| is_nonblank_text(s.as_str()));
    ui.on_shortcut_matches(|cat, act, key, q| {
        shortcut_matches(cat.as_str(), act.as_str(), key.as_str(), q.as_str())
    });
    ui.on_any_shortcut_matches(|skip_sec, q| any_shortcut_matches(skip_sec, q.as_str()));
    {
        let ui_weak = ui.as_weak();
        ui.on_set_fullscreen(move |next| {
            if let Some(ui) = ui_weak.upgrade() {
                apply_fullscreen_state(&ui, next);
            }
        });
    }

    // Open File(s)
    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_open_files(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let files = rfd::FileDialog::new()
                .add_filter(
                    "Media Files",
                    &[
                        "mp4", "mkv", "avi", "mov", "webm", "wmv", "m4v", "ts", "mp3", "flac",
                        "wav", "ogg", "aac", "m4a", "opus",
                    ],
                )
                .pick_files();
            let Some(paths) = files else { return };
            if paths.is_empty() {
                return;
            }
            let mut c = ctrl.borrow_mut();
            let queue: Vec<MediaEntry> = paths
                .iter()
                .map(|p| MediaEntry {
                    path: p.to_string_lossy().into_owned(),
                    name: p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Media")
                        .to_string(),
                    folder: p
                        .parent()
                        .and_then(|d| d.file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("Media")
                        .to_string(),
                    artist: String::new(),
                    is_folder: false,
                    is_audio: is_media_path(p).unwrap_or(false),
                    size_bytes: 0,
                    duration_ms: 0,
                    position_ms: 0,
                    watched: false,
                })
                .collect();
            c.queue = queue;
            c.queue_idx = 0;
            sync_queue_ui(&ui, &c);
            let first = c.queue[0].clone();
            play_entry(&ui, &mut c, &first, false);
            ui.invoke_focus_main();
        });
    }

    // Open Folder
    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_open_folder(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Some(folder) = rfd::FileDialog::new().pick_folder() else {
                return;
            };
            let folder_str = folder.to_string_lossy().into_owned();
            let mut c = ctrl.borrow_mut();
            if !c.state.media_folders.contains(&folder_str) {
                c.state.media_folders.push(folder_str.clone());
            }
            if !c.state.frequent_folders.contains(&folder_str) {
                c.state.frequent_folders.insert(0, folder_str);
            }
            c.state.save();
            push_nav(&mut c, 1, Some(folder));
            ui.set_in_player(false);
            ui.set_compact_drawer_section(-1);
            sync_library_views(&ui, &c);
            ui.invoke_focus_main();
        });
    }

    // Open Network Stream
    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_open_stream(move |url, pl_name| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let url_str = url.trim().to_string();
            if url_str.is_empty() {
                return;
            }
            let mut c = ctrl.borrow_mut();
            let pl_clean = pl_name.trim().to_string();
            if !pl_clean.is_empty() {
                let id = pl_clean.to_lowercase().replace(' ', "-");
                if let Some(existing) = c.state.playlists.iter_mut().find(|p| p.id == id) {
                    existing.items.push(url_str.clone());
                } else {
                    c.state.playlists.push(PlaylistRecord {
                        id,
                        name: pl_clean,
                        items: vec![url_str.clone()],
                    });
                }
            }
            let entry = MediaEntry {
                path: url_str.clone(),
                name: url_str,
                folder: "Network".to_string(),
                artist: String::new(),
                is_folder: false,
                is_audio: false,
                size_bytes: 0,
                duration_ms: 0,
                position_ms: 0,
                watched: false,
            };
            play_entry(&ui, &mut c, &entry, true);
        });
    }

    // Section / Compact In-Player Drawer / Navigation / Search / Sort
    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_select_section(move |sec| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            c.search_query.clear();
            ui.set_search_query(SharedString::default());
            push_nav(&mut c, sec, None);
            sync_library_views(&ui, &c);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_select_compact_section(move |sec| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let cur_drawer = ui.get_compact_drawer_section();
            ui.set_compact_playlist_open(false);
            if cur_drawer == sec {
                ui.set_compact_drawer_section(-1);
                return;
            }
            let mut c = ctrl.borrow_mut();
            c.search_query.clear();
            ui.set_search_query(SharedString::default());
            c.section = sec;
            c.current_dir = None;
            c.back_stack.clear();
            c.fwd_stack.clear();
            ui.set_compact_drawer_section(sec);
            sync_library_views(&ui, &c);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_compact_playlist_back(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.set_compact_playlist_open(false);
            let mut c = ctrl.borrow_mut();
            c.search_query.clear();
            ui.set_search_query(SharedString::default());
            sync_library_views(&ui, &c);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_go_back(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            if let Some((sec, dir)) = c.back_stack.pop() {
                let cur = (c.section, c.current_dir.clone());
                c.fwd_stack.push(cur);
                c.section = sec;
                c.current_dir = dir;
                sync_library_views(&ui, &c);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_go_forward(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            if let Some((sec, dir)) = c.fwd_stack.pop() {
                let cur = (c.section, c.current_dir.clone());
                c.back_stack.push(cur);
                c.section = sec;
                c.current_dir = dir;
                sync_library_views(&ui, &c);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_navigate_breadcrumb(move |path| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let p = path.to_string();
            let next_dir = if p.is_empty() { None } else { Some(PathBuf::from(p)) };
            let sec = c.section;
            push_nav(&mut c, sec, next_dir);
            sync_library_views(&ui, &c);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_cycle_sort(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            c.sort_mode = (c.sort_mode + 1) % 4;
            let label = match c.sort_mode {
                1 => "Sorted: Name (Z-A)",
                2 => "Sorted: File Size",
                3 => "Sorted: Media Type",
                _ => "Sorted: Name (A-Z)",
            };
            show_toast(&ui, &mut c, label);
            sync_library_views(&ui, &c);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_search_changed(move |q| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            c.search_query = q.to_string();
            sync_library_views(&ui, &c);
        });
    }

    // Playlists
    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_select_playlist(move |pid| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            c.selected_playlist_id = pid.to_string();
            c.section = 4;
            c.current_dir = None;
            if ui.get_in_player() {
                ui.set_compact_playlist_open(true);
            }
            sync_library_views(&ui, &c);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_create_playlist(move |name| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let clean = name.trim().to_string();
            if clean.is_empty() {
                return;
            }
            let mut c = ctrl.borrow_mut();
            let id = format!(
                "{}-{}",
                clean.to_lowercase().replace(' ', "-"),
                c.state.playlists.len() + 1
            );
            c.state.playlists.push(PlaylistRecord {
                id: id.clone(),
                name: clean.clone(),
                items: Vec::new(),
            });
            c.selected_playlist_id = id;
            c.state.save();
            show_toast(&ui, &mut c, &format!("Created playlist '{clean}'"));
            sync_library_views(&ui, &c);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_add_files_to_playlist(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Some(files) = rfd::FileDialog::new().pick_files() else {
                return;
            };
            let mut c = ctrl.borrow_mut();
            if c.state.playlists.is_empty() || !c.state.playlists.iter().any(|p| p.id == c.selected_playlist_id) {
                if let Some(first) = c.state.playlists.first() {
                    c.selected_playlist_id = first.id.clone();
                } else {
                    c.state.playlists.push(PlaylistRecord {
                        id: "my-playlist-1".to_string(),
                        name: "My Playlist".to_string(),
                        items: Vec::new(),
                    });
                    c.selected_playlist_id = "my-playlist-1".to_string();
                }
            }
            let pid = c.selected_playlist_id.clone();
            if let Some(pl) = c.state.playlists.iter_mut().find(|p| p.id == pid) {
                for f in files {
                    let s = f.to_string_lossy().into_owned();
                    if !pl.items.contains(&s) {
                        pl.items.push(s);
                    }
                }
            }
            c.state.save();
            sync_library_views(&ui, &c);
        });
    }

    // Open or Enqueue Media Item / Folder
    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_open_item(move |item| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            if item.is_folder {
                let target = PathBuf::from(item.path.as_str());
                let sec = if c.section == 0 { 1 } else { c.section };
                push_nav(&mut c, sec, Some(target));
                sync_library_views(&ui, &c);
                return;
            }

            let mut queue = Vec::new();
            let model = if ui.get_in_player() && ui.get_compact_drawer_section() > 0 {
                ui.get_compact_items()
            } else {
                ui.get_browser_items()
            };
            for i in 0..model.row_count() {
                if let Some(row) = model.row_data(i) {
                    if !row.is_folder {
                        queue.push(MediaEntry {
                            path: row.path.to_string(),
                            name: row.name.to_string(),
                            folder: row.folder.to_string(),
                            artist: row.artist.to_string(),
                            is_folder: false,
                            is_audio: row.is_audio,
                            size_bytes: 0,
                            duration_ms: 0,
                            position_ms: 0,
                            watched: row.watched,
                        });
                    }
                }
            }

            let target = MediaEntry {
                path: item.path.to_string(),
                name: item.name.to_string(),
                folder: item.folder.to_string(),
                artist: item.artist.to_string(),
                is_folder: false,
                is_audio: item.is_audio,
                size_bytes: 0,
                duration_ms: 0,
                position_ms: 0,
                watched: item.watched,
            };

            if let Some(idx) = queue.iter().position(|e| e.path == target.path) {
                c.queue = queue;
                c.queue_idx = idx;
                c.shuffle_played = vec![idx];
                sync_queue_ui(&ui, &c);
                play_entry(&ui, &mut c, &target, false);
            } else {
                play_entry(&ui, &mut c, &target, true);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_play_queue_item(move |item| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let target_path = item.path.to_string();
            if let Some(idx) = c.queue.iter().position(|e| e.path == target_path) {
                c.queue_idx = idx;
                let entry = c.queue[idx].clone();
                play_entry(&ui, &mut c, &entry, false);
            } else {
                let target = MediaEntry {
                    path: target_path,
                    name: item.name.to_string(),
                    folder: item.folder.to_string(),
                    artist: item.artist.to_string(),
                    is_folder: false,
                    is_audio: item.is_audio,
                    size_bytes: 0,
                    duration_ms: 0,
                    position_ms: 0,
                    watched: item.watched,
                };
                play_entry(&ui, &mut c, &target, true);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_enqueue_item(move |item| {
            let Some(ui) = ui_weak.upgrade() else { return };
            if item.is_folder {
                return;
            }
            let mut c = ctrl.borrow_mut();
            let entry = MediaEntry {
                path: item.path.to_string(),
                name: item.name.to_string(),
                folder: item.folder.to_string(),
                artist: item.artist.to_string(),
                is_folder: false,
                is_audio: item.is_audio,
                size_bytes: 0,
                duration_ms: 0,
                position_ms: 0,
                watched: item.watched,
            };
            let name = entry.name.clone();
            c.queue.push(entry);
            sync_queue_ui(&ui, &c);
            show_toast(&ui, &mut c, &format!("Added '{name}' to Queue"));
        });
    }

    // Playback Controls & OSD
    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_show_osd(move |msg| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            show_shortcut_osd(&ui, &mut c, msg.as_str());
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_toggle_play(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let st = c.vlc.as_ref().map(|v| v.state());
            if matches!(st, Some(PlaybackState::Ended)) || c.ended_handled {
                c.ended_handled = false;
                if let Some(entry) = c.queue.get(c.queue_idx).cloned() {
                    play_entry(&ui, &mut c, &entry, false);
                } else if let Some(ref vlc) = c.vlc {
                    vlc.play();
                    ui.set_is_playing(true);
                }
                show_shortcut_osd(&ui, &mut c, "Space  •  Playing");
                ui.window().request_redraw();
            } else if let Some(ref vlc) = c.vlc {
                let playing = vlc.toggle_play_pause();
                ui.set_is_playing(playing);
                show_shortcut_osd(
                    &ui,
                    &mut c,
                    if playing {
                        "Space  •  Playing"
                    } else {
                        "Space  •  Paused"
                    },
                );
                ui.window().request_redraw();
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_stop_playback(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            c.ended_handled = false;
            let active_rec = c.vlc.as_ref().and_then(|v| v.recording_path().map(PathBuf::from));
            if let Some(ref mut vlc) = c.vlc {
                vlc.stop();
                vlc.clear_recording();
            }
            ui.set_is_playing(false);
            ui.set_is_recording(false);
            ui.set_has_frame(false);
            ui.set_progress(0.0);
            ui.set_current_time_str(SharedString::from("00:00:00"));
            if let Some(rec_file) = active_rec {
                append_log(&c.state, "INFO", &format!("Recording saved: {}", rec_file.display()));
                show_toast(&ui, &mut c, &format!("Recording saved: {}", rec_file.display()));
            }
            ui.window().request_redraw();
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_prev_item(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            if c.queue.is_empty() {
                return;
            }
            c.queue_idx = if c.queue_idx == 0 {
                c.queue.len() - 1
            } else {
                c.queue_idx - 1
            };
            let entry = c.queue[c.queue_idx].clone();
            play_entry(&ui, &mut c, &entry, false);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_next_item(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            if c.queue.is_empty() {
                return;
            }
            if ui.get_shuffle_enabled() && c.queue.len() > 1 {
                let salt = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.subsec_nanos() as usize)
                    .unwrap_or(1);
                if let Some(next) = advance_queue_on_end(
                    c.queue.len(),
                    c.queue_idx,
                    true,
                    true,
                    &c.shuffle_played,
                    salt,
                ) {
                    if c.shuffle_played.len() >= c.queue.len() {
                        c.shuffle_played.clear();
                    }
                    c.queue_idx = next;
                }
            } else {
                c.queue_idx = (c.queue_idx + 1) % c.queue.len();
            }
            let entry = c.queue[c.queue_idx].clone();
            play_entry(&ui, &mut c, &entry, false);
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_seek_normalized(move |pos| {
            let c = ctrl.borrow();
            if let Some(ref vlc) = c.vlc {
                vlc.set_position(pos);
            }
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_skip_seconds(move |sec| {
            let c = ctrl.borrow();
            if let Some(ref vlc) = c.vlc {
                vlc.skip_seconds(sec as i64);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_volume(move |v| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let c = ctrl.borrow();
            if let Some(ref vlc) = c.vlc {
                vlc.set_volume((v * 100.0).round() as i32);
                if v > 0.01 && ui.get_muted() {
                    vlc.set_mute(false);
                    ui.set_muted(false);
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_step_volume(move |delta| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let next = (ui.get_volume() + delta).clamp(0.0, 1.0);
            ui.set_volume(next);
            let pct = (next * 100.0).round() as i32;
            let mut c = ctrl.borrow_mut();
            if let Some(ref vlc) = c.vlc {
                vlc.set_volume(pct);
                if next > 0.01 && ui.get_muted() {
                    vlc.set_mute(false);
                    ui.set_muted(false);
                }
            }
            let arrow = if delta >= 0.0 { "↑" } else { "↓" };
            show_shortcut_osd(&ui, &mut c, &format!("{arrow}  •  Volume {pct}%"));
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_toggle_mute(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            if let Some(ref vlc) = c.vlc {
                let next = !vlc.is_muted();
                vlc.set_mute(next);
                ui.set_muted(next);
                show_shortcut_osd(
                    &ui,
                    &mut c,
                    if next {
                        "M  •  Muted"
                    } else {
                        "M  •  Unmuted"
                    },
                );
            }
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_rate(move |r| {
            let c = ctrl.borrow();
            if let Some(ref vlc) = c.vlc {
                vlc.set_rate(r);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_step_rate(move |delta| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let next = (ui.get_playback_rate() + delta).clamp(0.25, 3.0);
            ui.set_playback_rate(next);
            let mut c = ctrl.borrow_mut();
            if let Some(ref vlc) = c.vlc {
                vlc.set_rate(next);
            }
            let key = if delta < 0.0 { "[" } else { "]" };
            show_shortcut_osd(&ui, &mut c, &format!("{key}  •  Speed {next:.2}x"));
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_take_snapshot(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let dir = {
                let configured = PathBuf::from(c.state.output_dir.trim());
                if !c.state.output_dir.trim().is_empty() {
                    let _ = std::fs::create_dir_all(&configured);
                    configured
                } else {
                    PathBuf::from(default_output_dir())
                }
            };
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let out = dir.join(format!("vlc-snapshot-{ts}.png"));
            let ok = c
                .vlc
                .as_ref()
                .map(|v| v.take_snapshot(&out))
                .unwrap_or(false);
            if ok {
                append_log(&c.state, "INFO", &format!("Snapshot saved: {}", out.display()));
                show_toast(&ui, &mut c, &format!("Saved snapshot: {}", out.display()));
            } else {
                show_toast(&ui, &mut c, "Snapshot only available during video playback");
            }
        });
    }

    // Live Media Recording via libVLC :sout=#duplicate{dst=display,dst=std{access=file,mux=mkv,...}}
    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_toggle_record(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            if c.current_path.is_empty() {
                show_toast(&ui, &mut c, "Play a media file or stream first to record");
                return;
            }
            let cur_path = c.current_path.clone();
            let is_url = cur_path.contains("://");
            let active_rec = c.vlc.as_ref().and_then(|v| v.recording_path().map(PathBuf::from));
            if let Some(rec_file) = active_rec {
                let pos_ms = c.vlc.as_ref().map(|v| v.time_ms()).unwrap_or(0);
                if let Some(ref mut vlc) = c.vlc {
                    vlc.stop();
                    vlc.clear_recording();
                    let _ = if is_url {
                        vlc.open_url(&cur_path)
                    } else {
                        vlc.open_path_with_record(Path::new(&cur_path), None, pos_ms).map(|_| ())
                    };
                }
                ui.set_is_recording(false);
                append_log(&c.state, "INFO", &format!("Recording saved: {}", rec_file.display()));
                show_toast(&ui, &mut c, &format!("Recording saved: {}", rec_file.display()));
                return;
            }

            let out_dir = {
                let configured = PathBuf::from(c.state.output_dir.trim());
                if !c.state.output_dir.trim().is_empty() {
                    let _ = std::fs::create_dir_all(&configured);
                    configured
                } else {
                    PathBuf::from(default_output_dir())
                }
            };
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let dst = out_dir.join(format!("vlc-rec-{ts}.mkv"));
            let pos_ms = c.vlc.as_ref().map(|v| v.time_ms()).unwrap_or(0);
            let res = if let Some(ref mut vlc) = c.vlc {
                if is_url {
                    vlc.open_url_with_record(&cur_path, Some(&dst))
                } else {
                    vlc.open_path_with_record(Path::new(&cur_path), Some(&dst), pos_ms)
                        .map(|_| ())
                }
            } else {
                Err("libvlc.dll not loaded".to_string())
            };
            match res {
                Ok(()) => {
                    ui.set_is_recording(true);
                    ui.set_is_playing(true);
                    append_log(&c.state, "INFO", &format!("Recording started: {}", dst.display()));
                    show_toast(&ui, &mut c, &format!("Recording → {}", dst.display()));
                }
                Err(e) => {
                    append_log(&c.state, "ERROR", &format!("Record failed: {e}"));
                    show_toast(&ui, &mut c, &format!("Recording failed: {e}"));
                }
            }
        });
    }

    // Quick Bookmarks (Ctrl+B) & Resume Prompt
    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_add_bookmark(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            if c.current_path.is_empty() {
                show_toast(&ui, &mut c, "Play a media file first to bookmark");
                return;
            }
            let ms = c.vlc.as_ref().map(|v| v.time_ms()).unwrap_or(0);
            let time_str = format_time_ms(ms);
            let cur_path = c.current_path.clone();
            let count = c.state.bookmarks.iter().filter(|b| b.path == cur_path).count() + 1;
            c.state.bookmarks.push(BookmarkRecord {
                path: cur_path,
                time_ms: ms,
                label: format!("Bookmark {count}"),
            });
            c.state.save();
            sync_bookmarks_ui(&ui, &c);
            show_shortcut_osd(&ui, &mut c, &format!("Ctrl + B  •  Bookmark {time_str}"));
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_jump_bookmark(move |ms| {
            let c = ctrl.borrow();
            if let Some(ref vlc) = c.vlc {
                vlc.set_time_ms(ms as i64);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_remove_bookmark(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let cur_path = c.current_path.clone();
            let mut seen = 0i32;
            let mut remove_pos = None;
            for (i, b) in c.state.bookmarks.iter().enumerate() {
                if b.path == cur_path {
                    if seen == idx {
                        remove_pos = Some(i);
                        break;
                    }
                    seen += 1;
                }
            }
            if let Some(pos) = remove_pos {
                c.state.bookmarks.remove(pos);
                c.state.save();
                sync_bookmarks_ui(&ui, &c);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_accept_resume(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            if let Some(ms) = c.resume_offer_ms.take() {
                if let Some(ref vlc) = c.vlc {
                    vlc.set_time_ms(ms);
                }
            }
            c.resume_until = None;
            ui.set_show_resume_prompt(false);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_dismiss_resume(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            c.resume_offer_ms = None;
            c.resume_until = None;
            ui.set_show_resume_prompt(false);
        });
    }

    // Audio / Subtitles / Video Filters / EQ
    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_select_audio_track(move |id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let ok = c
                .vlc
                .as_ref()
                .map(|v| v.set_audio_track(id))
                .unwrap_or(false);
            if ok {
                ui.set_current_audio_track(id);
                c.track_override_until = Some(Instant::now() + Duration::from_millis(800));
                let name = c
                    .cached_aud_tracks
                    .iter()
                    .find(|(tid, _)| *tid == id)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| format!("Track {id}"));
                show_toast(&ui, &mut c, &format!("Audio: {name}"));
            } else {
                sync_tracks_ui(&ui, &mut c);
            }
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_audio_delay(move |ms| {
            let mut c = ctrl.borrow_mut();
            c.state.audio_delay_ms = ms as i64;
            if let Some(ref vlc) = c.vlc {
                vlc.set_audio_delay_ms(ms as i64);
            }
            c.state.save();
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_select_sub_track(move |id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let ok = c
                .vlc
                .as_ref()
                .map(|v| v.set_subtitle_track(id))
                .unwrap_or(false);
            if ok {
                ui.set_current_sub_track(id);
                c.track_override_until = Some(Instant::now() + Duration::from_millis(800));
                let name = c
                    .cached_sub_tracks
                    .iter()
                    .find(|(tid, _)| *tid == id)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| format!("Track {id}"));
                show_toast(&ui, &mut c, &format!("Subtitles: {name}"));
            } else {
                sync_tracks_ui(&ui, &mut c);
                show_toast(&ui, &mut c, "Could not switch subtitle track");
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_refresh_tracks(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            c.track_override_until = None;
            sync_tracks_ui(&ui, &mut c);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_load_subtitle_file(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Some(path) = rfd::FileDialog::new()
                .add_filter("Subtitle Files", &["srt", "ass", "ssa", "vtt", "sub"])
                .pick_file()
            else {
                return;
            };
            let mut c = ctrl.borrow_mut();
            let ok = c
                .vlc
                .as_ref()
                .map(|v| v.add_subtitle_file(&path))
                .unwrap_or(false);
            if ok {
                if !c.manual_sub_files.contains(&path) {
                    c.manual_sub_files.push(path);
                }
                c.track_override_until = None;
                c.cached_sub_tracks.clear();
                show_toast(&ui, &mut c, "Subtitle track loaded");
                sync_tracks_ui(&ui, &mut c);
            } else {
                show_toast(&ui, &mut c, "Start video playback before loading subtitles");
            }
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_sub_delay(move |ms| {
            let mut c = ctrl.borrow_mut();
            c.state.subtitle_delay_ms = ms as i64;
            if let Some(ref vlc) = c.vlc {
                vlc.set_subtitle_delay_ms(ms as i64);
            }
            c.state.save();
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_cycle_sub_autodetect(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let cur_idx = SUB_AUTODETECT_MODES
                .iter()
                .position(|&m| m == c.state.sub_autodetect)
                .unwrap_or(2);
            let next = SUB_AUTODETECT_MODES[(cur_idx + 1) % SUB_AUTODETECT_MODES.len()];
            c.state.sub_autodetect = next.to_string();
            if let Some(ref mut vlc) = c.vlc {
                vlc.sub_autodetect_fuzzy = sub_autodetect_fuzzy_of(next);
            }
            c.state.save();
            ui.set_sub_autodetect(SharedString::from(next));
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_toggle_eq(move |on| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            c.state.eq_enabled = on;
            let preamp = c.state.eq_preamp;
            let bands = c.state.eq_bands;
            if let Some(ref mut vlc) = c.vlc {
                vlc.apply_equalizer(on, preamp, &bands);
            }
            c.state.save();
            sync_eq_ui(&ui, &c);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_cycle_eq_preset(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            if c.eq_presets.is_empty() {
                return;
            }
            let next_idx = (c.state.eq_preset_index + 1) % (c.eq_presets.len() as i32);
            c.state.eq_preset_index = next_idx;
            if let Some(ref vlc) = c.vlc {
                let (preamp, bands) = vlc.equalizer_preset_values(next_idx as u32);
                c.state.eq_preamp = preamp;
                c.state.eq_bands = bands;
            }
            c.state.eq_enabled = true;
            let preamp = c.state.eq_preamp;
            let bands = c.state.eq_bands;
            if let Some(ref mut vlc) = c.vlc {
                vlc.apply_equalizer(true, preamp, &bands);
            }
            c.state.save();
            sync_eq_ui(&ui, &c);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_eq_preamp(move |db| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            c.state.eq_preamp = db;
            c.state.eq_enabled = true;
            let bands = c.state.eq_bands;
            if let Some(ref mut vlc) = c.vlc {
                vlc.apply_equalizer(true, db, &bands);
            }
            sync_eq_ui(&ui, &c);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_eq_band(move |idx, db| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            if let Some(slot) = c.state.eq_bands.get_mut(idx as usize) {
                *slot = db;
            }
            c.state.eq_enabled = true;
            let preamp = c.state.eq_preamp;
            let bands = c.state.eq_bands;
            if let Some(ref mut vlc) = c.vlc {
                vlc.apply_equalizer(true, preamp, &bands);
            }
            sync_eq_ui(&ui, &c);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_apply_video_adjust(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let c = ctrl.borrow();
            if let Some(ref vlc) = c.vlc {
                vlc.set_video_adjust(
                    ui.get_video_adjust_enabled(),
                    ui.get_vid_contrast(),
                    ui.get_vid_brightness(),
                    ui.get_vid_hue().round() as i32,
                    ui.get_vid_saturation(),
                    ui.get_vid_gamma(),
                );
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_reset_video_adjust(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.set_video_adjust_enabled(false);
            ui.set_vid_brightness(1.0);
            ui.set_vid_contrast(1.0);
            ui.set_vid_hue(0.0);
            ui.set_vid_saturation(1.0);
            ui.set_vid_gamma(1.0);
            ui.set_active_crop(SharedString::from("Default"));
            ui.set_active_aspect(SharedString::from("Default"));
            let c = ctrl.borrow();
            if let Some(ref vlc) = c.vlc {
                vlc.set_video_adjust(false, 1.0, 1.0, 0, 1.0, 1.0);
                vlc.set_crop("Default");
                vlc.set_aspect_ratio("Default");
            }
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_crop(move |ratio| {
            let c = ctrl.borrow();
            if let Some(ref vlc) = c.vlc {
                vlc.set_crop(ratio.as_str());
            }
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_aspect(move |ratio| {
            let c = ctrl.borrow();
            if let Some(ref vlc) = c.vlc {
                vlc.set_aspect_ratio(ratio.as_str());
            }
        });
    }

    // Theme, Accent, Toolbar Customize, Settings & Onboarding
    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_theme_mode(move |mode| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let sys_light = win32_frame::system_prefers_light();
            let theme = Theme::get(&ui);
            theme.set_system_is_light(sys_light);
            theme.set_mode(mode);
            let resolved_light = mode == 1 || (mode == 2 && sys_light);
            win32_frame::update_window_theme(ui.window(), resolved_light);
            let mut c = ctrl.borrow_mut();
            c.state.theme_mode = mode;
            c.state.save();
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_accent_index(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            Theme::get(&ui).set_accent_index(idx);
            let mut c = ctrl.borrow_mut();
            c.state.accent_index = idx;
            c.state.save();
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_toggle_toolbar_item(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Some(&(id, _)) = ALL_TOOLBAR_CONTROLS.get(idx as usize) else {
                return;
            };
            let mut c = ctrl.borrow_mut();
            if c.toolbar_backup.is_none() {
                c.toolbar_backup = Some(c.state.toolbar_items.clone());
            }
            if let Some(pos) = c.state.toolbar_items.iter().position(|t| t == id) {
                c.state.toolbar_items.remove(pos);
            } else {
                c.state.toolbar_items.push(id.to_string());
            }
            sync_toolbar(&ui, &c);
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_begin_customize_toolbar(move || {
            let mut c = ctrl.borrow_mut();
            c.toolbar_backup = Some(c.state.toolbar_items.clone());
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_cancel_customize_toolbar(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            if let Some(prev) = c.toolbar_backup.take() {
                c.state.toolbar_items = prev;
                sync_toolbar(&ui, &c);
            }
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_embedded_sub_format(move |on| {
            let mut c = ctrl.borrow_mut();
            c.state.embedded_sub_format = on;
            c.state.save();
            schedule_sub_style_reload(&mut c, true);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_apply_sub_preset(move |preset| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            if apply_sub_preset_to_state(&mut c.state, preset.as_str()) {
                c.state.save();
                sync_sub_style_ui(&ui, &c.state);
                schedule_sub_style_reload(&mut c, true);
                let label = match preset.as_str() {
                    "cinema" => "Cinema",
                    "boxed" => "Boxed",
                    "clean" => "Clean",
                    "reset" => "Default",
                    _ => "Classic",
                };
                show_toast(&ui, &mut c, &format!("Subtitle style: {label}"));
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_step_sub_font(move |delta| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let cur = SUB_FONTS
                .iter()
                .position(|&f| f.eq_ignore_ascii_case(&c.state.sub_font))
                .unwrap_or(0) as i32;
            let len = SUB_FONTS.len() as i32;
            let next_idx = (cur + delta).rem_euclid(len) as usize;
            c.state.sub_font = SUB_FONTS[next_idx].to_string();
            c.state.save();
            sync_sub_style_ui(&ui, &c.state);
            schedule_sub_style_reload(&mut c, true);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_sub_text_color(move |hex| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            c.state.sub_text_color = hex.to_uppercase();
            c.state.save();
            sync_sub_style_ui(&ui, &c.state);
            schedule_sub_style_reload(&mut c, true);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_sub_outline_color(move |hex| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            c.state.sub_outline_color = hex.to_uppercase();
            c.state.save();
            sync_sub_style_ui(&ui, &c.state);
            schedule_sub_style_reload(&mut c, true);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_sub_bg_color(move |hex| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            c.state.sub_bg_color = hex.to_uppercase();
            c.state.save();
            sync_sub_style_ui(&ui, &c.state);
            schedule_sub_style_reload(&mut c, true);
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_sub_text_scale(move |s| {
            let mut c = ctrl.borrow_mut();
            c.state.sub_text_scale = s.clamp(50, 250);
            c.state.save();
            schedule_sub_style_reload(&mut c, false);
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_sub_text_opacity(move |o| {
            let mut c = ctrl.borrow_mut();
            c.state.sub_text_opacity = o.clamp(10, 100);
            c.state.save();
            schedule_sub_style_reload(&mut c, false);
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_sub_outline_thickness(move |t| {
            let mut c = ctrl.borrow_mut();
            c.state.sub_outline_thickness = t.clamp(0, 10);
            c.state.save();
            schedule_sub_style_reload(&mut c, false);
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_sub_bg_opacity(move |o| {
            let mut c = ctrl.borrow_mut();
            c.state.sub_bg_opacity = o.clamp(0, 100);
            c.state.save();
            schedule_sub_style_reload(&mut c, false);
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_sub_shadow_opacity(move |s| {
            let mut c = ctrl.borrow_mut();
            c.state.sub_shadow_opacity = s.clamp(0, 100);
            c.state.save();
            schedule_sub_style_reload(&mut c, false);
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_set_sub_margin(move |m| {
            let mut c = ctrl.borrow_mut();
            c.state.sub_margin = m.clamp(0, 150);
            c.state.save();
            schedule_sub_style_reload(&mut c, false);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_save_settings(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            c.toolbar_backup = None;
            c.state.confirm_dialogs = ui.get_confirm_dialogs();
            c.state.auto_updates = ui.get_auto_updates();
            c.state.developer_mode = ui.get_developer_mode();
            c.state.save_log = ui.get_save_log();
            c.state.log_level = ui.get_log_level().to_string();
            c.state.show_shortcut_osd = ui.get_show_shortcut_osd();
            c.state.embedded_sub_format = ui.get_embedded_sub_format();
            c.state.language = ui.get_language().to_string();
            c.state.save_history = ui.get_save_history();
            c.state.start_in_player = ui.get_start_in_player();
            c.state.default_miniplayer_floating = ui.get_default_miniplayer_floating();
            c.state.auto_resume = ui.get_auto_resume();
            c.state.default_repeat = ui.get_default_repeat();
            c.state.default_shuffle = ui.get_default_shuffle();
            c.state.hw_accel = ui.get_hw_accel();
            c.state.save();
        });
    }

    // Live Settings Search, i18n, Global/Media/System Controls & Confirmations
    {
        let ui_weak = ui.as_weak();
        ui.on_settings_search_changed(move |q| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let vis = compute_settings_cat_visible(q.as_str());
            let next_cat = first_visible_category(&vis, ui.get_settings_category());
            ui.set_settings_cat_visible(ModelRc::new(VecModel::from(vis)));
            ui.set_settings_category(next_cat);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_cycle_language(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let cur = lang_index_of(&c.state.language) as usize;
            let next_idx = (cur + 1) % LANGUAGES.len();
            let next = LANGUAGES[next_idx];
            c.state.language = next.to_string();
            c.state.save();
            ui.set_language(SharedString::from(next));
            Strings::get(&ui).set_lang_index(next_idx as i32);
            sync_library_views(&ui, &c);
            append_log(&c.state, "INFO", &format!("Language switched to {next}"));
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_cycle_log_level(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let cur = LOG_LEVELS.iter().position(|&l| l == c.state.log_level).unwrap_or(0);
            let next = LOG_LEVELS[(cur + 1) % LOG_LEVELS.len()];
            c.state.log_level = next.to_string();
            c.state.save();
            ui.set_log_level(SharedString::from(next));
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_check_updates(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            append_log(&c.state, "INFO", "Manual update check requested (local build)");
            show_toast(&ui, &mut c, "Local build (v0.1.0) — online update checks are disabled");
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_cycle_wheel_step(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let cur = WHEEL_STEPS.iter().position(|&v| v == c.state.wheel_volume_step).unwrap_or(1);
            let next = WHEEL_STEPS[(cur + 1) % WHEEL_STEPS.len()];
            c.state.wheel_volume_step = next;
            c.state.save();
            ui.set_wheel_volume_step(next);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_cycle_skip_interval(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let cur = SKIP_INTERVALS.iter().position(|&v| v == c.state.skip_interval_sec).unwrap_or(1);
            let next = SKIP_INTERVALS[(cur + 1) % SKIP_INTERVALS.len()];
            c.state.skip_interval_sec = next;
            c.state.save();
            ui.set_skip_interval_sec(next);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_cycle_default_rate(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let cur = DEFAULT_RATES
                .iter()
                .position(|&v| (v - c.state.default_rate).abs() < 0.05)
                .unwrap_or(2);
            let next = DEFAULT_RATES[(cur + 1) % DEFAULT_RATES.len()];
            c.state.default_rate = next;
            c.state.save();
            ui.set_default_rate(next);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_cycle_default_crop(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let cur = CROP_MODES.iter().position(|&v| v == c.state.default_crop).unwrap_or(0);
            let next = CROP_MODES[(cur + 1) % CROP_MODES.len()];
            c.state.default_crop = next.to_string();
            c.state.save();
            ui.set_default_crop(SharedString::from(next));
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_cycle_default_aspect(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let cur = ASPECT_MODES.iter().position(|&v| v == c.state.default_aspect).unwrap_or(0);
            let next = ASPECT_MODES[(cur + 1) % ASPECT_MODES.len()];
            c.state.default_aspect = next.to_string();
            c.state.save();
            ui.set_default_aspect(SharedString::from(next));
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_cycle_network_caching(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let cur = NET_CACHE_MS.iter().position(|&v| v == c.state.network_caching_ms).unwrap_or(2);
            let next = NET_CACHE_MS[(cur + 1) % NET_CACHE_MS.len()];
            c.state.network_caching_ms = next;
            if let Some(ref mut vlc) = c.vlc {
                vlc.network_caching_ms = next;
            }
            c.state.save();
            ui.set_network_caching_ms(next as i32);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_cycle_file_caching(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let cur = FILE_CACHE_MS.iter().position(|&v| v == c.state.file_caching_ms).unwrap_or(1);
            let next = FILE_CACHE_MS[(cur + 1) % FILE_CACHE_MS.len()];
            c.state.file_caching_ms = next;
            if let Some(ref mut vlc) = c.vlc {
                vlc.file_caching_ms = next;
            }
            c.state.save();
            ui.set_file_caching_ms(next as i32);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_pick_output_dir(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Some(folder) = rfd::FileDialog::new().pick_folder() else { return };
            let s = folder.to_string_lossy().into_owned();
            let mut c = ctrl.borrow_mut();
            c.state.output_dir = s.clone();
            c.state.save();
            ui.set_output_dir(SharedString::from(s));
        });
    }

    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_open_output_dir(move || {
            let dir = ctrl.borrow().state.output_dir.clone();
            let target = if dir.trim().is_empty() { default_output_dir() } else { dir };
            let _ = std::fs::create_dir_all(&target);
            let _ = std::process::Command::new("explorer.exe").arg(&target).spawn();
        });
    }

    {
        ui.on_open_data_dir(move || {
            if let Some(dir) = state_file_path().parent().map(PathBuf::from) {
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_request_confirm_action(move |action| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let act = action.to_string();
            let need_confirm = ui.get_confirm_dialogs();
            if !need_confirm {
                execute_confirm_action(&ui, &mut ctrl.borrow_mut(), &act);
                return;
            }
            let (title, body) = match act.as_str() {
                "clear-history" => (
                    "Clear Recent History?",
                    "This removes all saved Continue Watching, Listen Again, and Recent playback entries.",
                ),
                "clear-bookmarks" => (
                    "Clear All Bookmarks?",
                    "This permanently removes every saved timestamp bookmark across all files.",
                ),
                "clear-network" => (
                    "Clear Network History?",
                    "This removes saved HTTP/HLS/RTSP stream URLs from your Recent list.",
                ),
                _ => ("Quit VLC?", "Media is currently loaded. Are you sure you want to close?"),
            };
            let ret_modal = if act == "quit" { -1 } else { ui.get_active_modal() };
            ui.set_confirm_return_modal(ret_modal);
            ctrl.borrow_mut().pending_confirm = Some(act);
            ui.set_confirm_title(SharedString::from(title));
            ui.set_confirm_message(SharedString::from(body));
            ui.set_active_modal(7);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_confirm_pending_action(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            let act = c.pending_confirm.take().unwrap_or_default();
            let ret_modal = ui.get_confirm_return_modal();
            ui.set_confirm_return_modal(-1);
            ui.set_active_modal(if act == "quit" { -1 } else { ret_modal });
            execute_confirm_action(&ui, &mut c, &act);
            ui.invoke_focus_main();
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_request_quit(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let should_confirm = ui.get_confirm_dialogs() && ui.get_has_active_media();
            if should_confirm {
                ui.invoke_request_confirm_action(SharedString::from("quit"));
            } else {
                ui.invoke_save_settings();
                let _ = ui.window().hide();
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_add_media_folder(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Some(folder) = rfd::FileDialog::new().pick_folder() else {
                return;
            };
            let s = folder.to_string_lossy().into_owned();
            let mut c = ctrl.borrow_mut();
            if !c.state.media_folders.contains(&s) {
                c.state.media_folders.push(s);
            }
            c.state.save();
            sync_library_views(&ui, &c);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_pick_onboarding_folder(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Some(folder) = rfd::FileDialog::new().pick_folder() else {
                return;
            };
            let s = folder.to_string_lossy().into_owned();
            ui.set_onboarding_folder(SharedString::from(&s));
            let mut c = ctrl.borrow_mut();
            if !c.state.media_folders.contains(&s) {
                c.state.media_folders.insert(0, s);
            }
            sync_library_views(&ui, &c);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_finish_onboarding(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            c.state.onboarding_done = true;
            c.state.save();
            ui.set_in_player(false);
            sync_library_views(&ui, &c);
            ui.invoke_focus_main();
        });
    }

    // 60Hz Video Frame + 5Hz Playback Status Timer
    let frame_timer = Timer::default();
    let mut last_seq = 0u64;
    let mut scratch_rgba: Vec<u8> = Vec::new();
    let mut tick_count = 0u32;

    {
        let ui_weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        frame_timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            tick_count = tick_count.wrapping_add(1);

            let hub = if ui.get_using_native_hwnd() {
                None
            } else {
                ctrl.borrow().frame_hub.clone()
            };
            if let Some(ref hub) = hub {
                if let Some(img) = hub.take_image(&mut last_seq, &mut scratch_rgba) {
                    ui.set_video_frame(img);
                    ui.set_has_frame(true);
                }
            }
            sync_bar_heights(&ui);
            let has_rn = HAS_RENDERING_NOTIFIER.load(AtomicOrdering::Acquire);
            if !has_rn {
                sync_native_video_geometry(&ui, true);
            } else if ui.get_native_video_visible() {
                sync_native_video_geometry(&ui, false);
                win32_frame::refresh_video_output_clip();
            }

            {
                let mut c = ctrl.borrow_mut();
                let now = Instant::now();
                let due_reload = c.sub_reload_at.is_some_and(|at| now >= at);
                if due_reload {
                    c.sub_reload_at = None;
                    reload_media_for_subtitle_style(&ui, &mut c);
                }
                let due_restore = c.pending_track_restore.is_some_and(|(_, _, at)| now >= at);
                if due_restore {
                    if let Some((aud_id, sub_id, _)) = c.pending_track_restore.take() {
                        if let Some(ref vlc) = c.vlc {
                            if aud_id > 0 {
                                let _ = vlc.set_audio_track(aud_id);
                            }
                            if sub_id != -1 {
                                let _ = vlc.set_subtitle_track(sub_id);
                            }
                        }
                        sync_tracks_ui(&ui, &mut c);
                    }
                }
            }

            if tick_count % 12 == 0 {
                let mut c = ctrl.borrow_mut();
                let now = Instant::now();
                if let Some(until) = c.toast_until {
                    if now >= until {
                        ui.set_toast_text(SharedString::default());
                        c.toast_until = None;
                    }
                }
                if let Some(until) = c.resume_until {
                    if now >= until {
                        ui.set_show_resume_prompt(false);
                        c.resume_offer_ms = None;
                        c.resume_until = None;
                    }
                }

                let mut ended = false;
                let mut should_sync_tracks = false;
                if let Some(ref vlc) = c.vlc {
                    let st = vlc.state();
                    let playing = matches!(st, PlaybackState::Playing | PlaybackState::Buffering);
                    if ui.get_has_active_media() {
                        ui.set_is_playing(playing);
                        let t = vlc.time_ms();
                        let len = vlc.length_ms();
                        if !c.ended_handled && st != PlaybackState::Ended {
                            ui.set_current_time_str(SharedString::from(format_time_ms(t)));
                            if len > 0 {
                                c.current_duration_ms = len;
                                ui.set_total_time_str(SharedString::from(format_time_ms(len)));
                                ui.set_total_duration_ms(len.clamp(0, i32::MAX as i64) as i32);
                                ui.set_progress((t as f32 / len as f32).clamp(0.0, 1.0));
                            }
                        }
                        if playing && (c.tracks_synced_for != c.current_path || tick_count % 60 == 0) {
                            should_sync_tracks = true;
                        }
                        if !c.current_path.is_empty() && len > 0 && !c.ended_handled {
                            let cur_path = c.current_path.clone();
                            c.state.update_progress(&cur_path, t, len);
                        }
                        if st == PlaybackState::Ended && !c.ended_handled {
                            ended = true;
                        }
                    }
                }
                if should_sync_tracks {
                    if c.tracks_synced_for != c.current_path {
                        c.tracks_synced_for = c.current_path.clone();
                        let aud_delay = c.state.audio_delay_ms;
                        let sub_delay = c.state.subtitle_delay_ms;
                        if let Some(ref vlc) = c.vlc {
                            vlc.set_audio_delay_ms(aud_delay);
                            vlc.set_subtitle_delay_ms(sub_delay);
                        }
                        sync_bookmarks_ui(&ui, &c);
                    }
                    sync_tracks_ui(&ui, &mut c);
                }

                if ended {
                    let finished_rec = c.vlc.as_mut().and_then(|v| {
                        let r = v.recording_path().map(PathBuf::from);
                        v.clear_recording();
                        r
                    });
                    if let Some(rec_file) = finished_rec {
                        ui.set_is_recording(false);
                        append_log(&c.state, "INFO", &format!("Recording saved: {}", rec_file.display()));
                        show_toast(&ui, &mut c, &format!("Recording saved: {}", rec_file.display()));
                    }
                    let salt = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.subsec_nanos() as usize)
                        .unwrap_or(1);
                    let repeat = ui.get_repeat_enabled();
                    let shuffle = ui.get_shuffle_enabled();
                    if let Some(next_idx) = advance_queue_on_end(
                        c.queue.len(),
                        c.queue_idx,
                        repeat,
                        shuffle,
                        &c.shuffle_played,
                        salt,
                    ) {
                        if shuffle && c.shuffle_played.len() >= c.queue.len() {
                            c.shuffle_played.clear();
                        }
                        c.queue_idx = next_idx;
                        let next = c.queue[next_idx].clone();
                        play_entry(&ui, &mut c, &next, false);
                    } else {
                        c.ended_handled = true;
                        ui.set_is_playing(false);
                        if c.current_duration_ms > 0 {
                            ui.set_progress(1.0);
                        }
                    }
                }
            }
        });
    }

    ui.run().expect("Event loop failed");
    ctrl.borrow().state.save();
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::NamedKey;

    #[test]
    fn filters_settings_categories_by_keyword() {
        let all = compute_settings_cat_visible("");
        assert_eq!(all.len(), 13);
        assert!(all.iter().all(|&v| v));
        assert_eq!(first_visible_category(&all, 4), 4);

        let eq = compute_settings_cat_visible("equalizer");
        assert!(eq[6]); // Audio
        assert!(!eq[0]); // General
        assert_eq!(first_visible_category(&eq, 0), 6);

        let none = compute_settings_cat_visible("zzzz-nonexistent");
        assert!(none.iter().all(|&v| !v));
        assert_eq!(first_visible_category(&none, 0), -1);
    }

    #[test]
    fn maps_ctrl_and_single_key_shortcuts() {
        assert_eq!(
            map_shortcut(Some("o"), None, true, false, false, false, false),
            Some(ShortcutAction::OpenFiles)
        );
        assert_eq!(
            map_shortcut(Some("b"), None, true, false, false, false, false),
            Some(ShortcutAction::AddBookmark)
        );
        assert_eq!(
            map_shortcut(Some("\\"), None, true, false, false, false, true),
            Some(ShortcutAction::ToggleHideUiCtrl)
        );
        assert_eq!(
            map_shortcut(None, Some(NamedKey::Space), false, false, false, false, false),
            Some(ShortcutAction::TogglePlay)
        );
        assert_eq!(
            map_shortcut(Some("f"), None, false, false, false, false, false),
            Some(ShortcutAction::ToggleFullscreen)
        );
        // Modals and open menus block non-Escape shortcuts
        assert_eq!(map_shortcut(Some("o"), None, true, false, true, false, false), None);
        assert_eq!(map_shortcut(Some("p"), None, true, false, false, true, false), None);
        assert_eq!(map_shortcut(None, Some(NamedKey::Space), false, false, true, false, false), None);
        assert_eq!(map_shortcut(None, Some(NamedKey::Space), false, false, false, true, false), None);
        // Alt and AltGr combos must never fire app/playback shortcuts
        assert_eq!(map_shortcut(Some("f"), None, false, true, false, false, false), None);
        assert_eq!(map_shortcut(Some("s"), None, false, true, false, false, false), None);
        assert_eq!(map_shortcut(Some("o"), None, true, true, false, false, false), None);
        // Typing into Search TextInput must not fire single-key playback shortcuts
        assert_eq!(map_shortcut(Some("f"), None, false, false, false, false, true), None);
        assert_eq!(
            map_shortcut(None, Some(NamedKey::Escape), false, false, true, true, true),
            Some(ShortcutAction::Escape)
        );
        // Toggle shortcuts ignore OS key auto-repeat; seek/volume/speed keep repeating
        assert!(shortcut_ignores_repeat(ShortcutAction::ToggleFullscreen));
        assert!(shortcut_ignores_repeat(ShortcutAction::TogglePlay));
        assert!(shortcut_ignores_repeat(ShortcutAction::ToggleMute));
        assert!(shortcut_ignores_repeat(ShortcutAction::ToggleHideUiCtrl));
        assert!(shortcut_ignores_repeat(ShortcutAction::ToggleHideUiKey));
        assert!(!shortcut_ignores_repeat(ShortcutAction::SeekBack10));
        assert!(!shortcut_ignores_repeat(ShortcutAction::SeekFwd10));
        assert!(!shortcut_ignores_repeat(ShortcutAction::VolUp));
        assert!(!shortcut_ignores_repeat(ShortcutAction::VolDown));
        assert!(!shortcut_ignores_repeat(ShortcutAction::SpeedDown));
        assert!(!shortcut_ignores_repeat(ShortcutAction::SpeedUp));
    }

    #[test]
    fn enforces_fullscreen_hover_hysteresis() {
        let h = 1080.0;
        // Neutral center keeps bars hidden
        assert_eq!(update_fullscreen_hover_hysteresis(false, false, Some(500.0), h, false), (false, false));
        // Entering top <= 44 opens top bar
        assert_eq!(update_fullscreen_hover_hysteresis(false, false, Some(40.0), h, false), (true, false));
        // Moving into hysteresis band 45..91 keeps top bar open
        assert_eq!(update_fullscreen_hover_hysteresis(true, false, Some(80.0), h, false), (true, false));
        // Crossing >= 92 closes top bar (unless dragging)
        assert_eq!(update_fullscreen_hover_hysteresis(true, false, Some(95.0), h, false), (false, false));
        assert_eq!(update_fullscreen_hover_hysteresis(true, false, Some(150.0), h, true), (true, false));
        // Entering bottom >= H - 60 opens bottom bar; hysteresis stays > H - 104
        assert_eq!(update_fullscreen_hover_hysteresis(false, false, Some(1030.0), h, false), (false, true));
        assert_eq!(update_fullscreen_hover_hysteresis(false, true, Some(990.0), h, false), (false, true));
        assert_eq!(update_fullscreen_hover_hysteresis(false, true, Some(960.0), h, false), (false, false));
        // CursorLeft closes unless left button drag active
        assert_eq!(update_fullscreen_hover_hysteresis(true, true, None, h, false), (false, false));
    }

    #[test]
    fn validates_stream_urls_and_nonblank_text() {
        assert!(is_valid_stream_url("https://example.com/live.m3u8"));
        assert!(is_valid_stream_url("rtsp://192.168.1.10:554/stream"));
        assert!(is_valid_stream_url("udp://@:1234"));
        assert!(!is_valid_stream_url("http://"));
        assert!(!is_valid_stream_url("ftp://example.com/file"));
        assert!(!is_valid_stream_url("not a url"));
        assert!(!is_valid_stream_url("https://bad host/a"));

        assert!(is_nonblank_text("Favorites"));
        assert!(!is_nonblank_text(""));
        assert!(!is_nonblank_text("   \t\n "));
    }

    #[test]
    fn advances_queue_respecting_repeat_and_shuffle() {
        // Single item
        assert_eq!(advance_queue_on_end(1, 0, false, false, &[0], 3), None);
        assert_eq!(advance_queue_on_end(1, 0, true, false, &[0], 3), Some(0));
        // Sequential queue stops at end when repeat=false
        assert_eq!(advance_queue_on_end(3, 1, false, false, &[], 0), Some(2));
        assert_eq!(advance_queue_on_end(3, 2, false, false, &[], 0), None);
        assert_eq!(advance_queue_on_end(3, 2, true, false, &[], 0), Some(0));
        // Shuffle avoids already-played tracks and stops when all played & repeat=false
        assert_eq!(advance_queue_on_end(3, 0, false, true, &[0, 2], 0), Some(1));
        assert_eq!(advance_queue_on_end(3, 1, false, true, &[0, 1, 2], 0), None);
        assert_ne!(advance_queue_on_end(3, 1, true, true, &[0, 1, 2], 0), None);
        assert_ne!(advance_queue_on_end(3, 1, true, true, &[0, 1, 2], 0), Some(1));
    }

    #[test]
    fn maps_subtitle_autodetect_and_shortcut_filter() {
        assert_eq!(sub_autodetect_fuzzy_of("Disabled"), 0);
        assert_eq!(sub_autodetect_fuzzy_of("Any subtitle in folder"), 1);
        assert_eq!(sub_autodetect_fuzzy_of("Contains movie name"), 2);
        assert_eq!(sub_autodetect_fuzzy_of("Movie name + extra chars"), 3);
        assert_eq!(sub_autodetect_fuzzy_of("Exact movie name"), 4);

        assert!(shortcut_matches("Playback", "Seek backward 30s", "Left", "30s"));
        assert!(any_shortcut_matches(30, "30s"));
        assert!(!any_shortcut_matches(10, "nonexistent-hotkey"));
    }

    #[test]
    fn snaps_bar_heights_to_physical_pixels() {
        let (top1, bot1, th1, bh1, hl1) = snapped_bar_metrics(1.0);
        assert_eq!((top1, bot1), (38, 54));
        assert!((th1 - 38.0).abs() < 1e-5);
        assert!((bh1 - 54.0).abs() < 1e-5);
        assert!((hl1 - 1.0).abs() < 1e-5);

        let (top125, bot125, th125, bh125, hl125) = snapped_bar_metrics(1.25);
        assert_eq!((top125, bot125), (48, 68));
        assert!((th125 * 1.25 - 48.0).abs() < 1e-4);
        assert!((bh125 * 1.25 - 68.0).abs() < 1e-4);
        assert!((hl125 * 1.25 - 1.0).abs() < 1e-4);
        assert!(((th125 - hl125) * 1.25 - 47.0).abs() < 1e-4);

        let (top150, bot150, th150, bh150, hl150) = snapped_bar_metrics(1.5);
        assert_eq!((top150, bot150), (57, 81));
        assert!((th150 * 1.5 - 57.0).abs() < 1e-4);
        assert!((bh150 * 1.5 - 81.0).abs() < 1e-4);
        assert!((hl150 * 1.5 - 1.0).abs() < 1e-4);
    }
}
