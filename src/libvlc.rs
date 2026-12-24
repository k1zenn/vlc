use libloading::Library;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::ffi::{CStr, CString, c_char, c_float, c_int, c_uint, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Arc, Mutex};

#[repr(C)]
struct LibvlcInstance {
    _private: [u8; 0],
}

#[repr(C)]
struct LibvlcMedia {
    _private: [u8; 0],
}

#[repr(C)]
struct LibvlcMediaPlayer {
    _private: [u8; 0],
}

#[repr(C)]
struct LibvlcEqualizer {
    _private: [u8; 0],
}

#[repr(C)]
struct LibvlcTrackDescription {
    i_id: c_int,
    psz_name: *mut c_char,
    p_next: *mut LibvlcTrackDescription,
}

#[derive(Clone, Debug)]
pub struct TrackInfo {
    pub id: i32,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlaybackState {
    Idle,
    Opening,
    Buffering,
    Playing,
    Paused,
    Stopped,
    Ended,
    Error,
}

type VideoLockCb = unsafe extern "C" fn(opaque: *mut c_void, planes: *mut *mut c_void) -> *mut c_void;
type VideoUnlockCb = unsafe extern "C" fn(opaque: *mut c_void, picture: *mut c_void, planes: *const *mut c_void);
type VideoDisplayCb = unsafe extern "C" fn(opaque: *mut c_void, picture: *mut c_void);
type VideoFormatCb = unsafe extern "C" fn(
    opaque: *mut *mut c_void,
    chroma: *mut c_char,
    width: *mut c_uint,
    height: *mut c_uint,
    pitches: *mut c_uint,
    lines: *mut c_uint,
) -> c_uint;
type VideoCleanupCb = unsafe extern "C" fn(opaque: *mut c_void);

#[cfg(target_os = "windows")]
unsafe extern "system" {
    fn SetDllDirectoryW(lpPathName: *const u16) -> i32;
}

struct SharedFrame {
    ready_buf: Vec<u8>,
    width: u32,
    height: u32,
    seq: u64,
}

pub struct FrameHub {
    decode_buf: Mutex<Vec<u8>>,
    dims: Mutex<(u32, u32)>,
    shared: Mutex<SharedFrame>,
}

impl FrameHub {
    fn new() -> Self {
        Self {
            decode_buf: Mutex::new(Vec::new()),
            dims: Mutex::new((0, 0)),
            shared: Mutex::new(SharedFrame {
                ready_buf: Vec::new(),
                width: 0,
                height: 0,
                seq: 0,
            }),
        }
    }

    pub fn take_image(&self, last_seq: &mut u64, scratch: &mut Vec<u8>) -> Option<Image> {
        let mut guard = self.shared.lock().ok()?;
        if guard.seq == *last_seq || guard.width == 0 || guard.height == 0 {
            return None;
        }
        let w = guard.width;
        let h = guard.height;
        let expected = (w as usize) * (h as usize) * 4;
        if guard.ready_buf.len() < expected {
            return None;
        }
        scratch.resize(expected, 0);
        std::mem::swap(&mut guard.ready_buf, scratch);
        *last_seq = guard.seq;
        drop(guard);

        let pixel_buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&scratch[..expected], w, h);
        Some(Image::from_rgba8(pixel_buf))
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.width = 0;
            guard.height = 0;
            guard.seq += 1;
        }
    }
}

unsafe extern "C" fn video_setup_cb(
    opaque: *mut *mut c_void,
    chroma: *mut c_char,
    width: *mut c_uint,
    height: *mut c_uint,
    pitches: *mut c_uint,
    lines: *mut c_uint,
) -> c_uint {
    unsafe {
        if opaque.is_null() || (*opaque).is_null() {
            return 0;
        }
        let hub = &*((*opaque) as *const FrameHub);

        let rgba = b"RGBA";
        for (i, &b) in rgba.iter().enumerate() {
            *chroma.add(i) = b as c_char;
        }

        let w = (*width).clamp(1, 3840);
        let h = (*height).clamp(1, 2160);
        *width = w;
        *height = h;
        *pitches = w * 4;
        *lines = h;

        let size = (w as usize) * (h as usize) * 4;
        if let Ok(mut dims) = hub.dims.lock() {
            *dims = (w, h);
        }
        if let Ok(mut dec) = hub.decode_buf.lock() {
            dec.resize(size, 0);
        }
        if let Ok(mut sh) = hub.shared.lock() {
            sh.ready_buf.resize(size, 0);
            sh.width = w;
            sh.height = h;
        }
        1
    }
}

unsafe extern "C" fn video_cleanup_cb(_opaque: *mut c_void) {}

unsafe extern "C" fn video_lock_cb(opaque: *mut c_void, planes: *mut *mut c_void) -> *mut c_void {
    unsafe {
        if opaque.is_null() {
            return ptr::null_mut();
        }
        let hub = &*(opaque as *const FrameHub);
        if let Ok(mut dec) = hub.decode_buf.lock() {
            *planes = dec.as_mut_ptr() as *mut c_void;
        }
        ptr::null_mut()
    }
}

unsafe extern "C" fn video_unlock_cb(
    _opaque: *mut c_void,
    _picture: *mut c_void,
    _planes: *const *mut c_void,
) {
}

unsafe extern "C" fn video_display_cb(opaque: *mut c_void, _picture: *mut c_void) {
    if opaque.is_null() {
        return;
    }
    let hub = unsafe { &*(opaque as *const FrameHub) };
    let (w, h) = hub.dims.lock().map(|d| *d).unwrap_or((0, 0));
    if w == 0 || h == 0 {
        return;
    }
    let expected = (w as usize) * (h as usize) * 4;
    if let (Ok(mut dec), Ok(mut sh)) = (hub.decode_buf.lock(), hub.shared.lock()) {
        if dec.len() >= expected {
            if sh.ready_buf.len() != dec.len() {
                sh.ready_buf.resize(dec.len(), 0);
            }
            std::mem::swap(&mut *dec, &mut sh.ready_buf);
            sh.width = w;
            sh.height = h;
            sh.seq += 1;
        }
    }
}

#[allow(dead_code)]
struct VlcApi {
    _lib: Library,
    libvlc_free: unsafe extern "C" fn(*mut c_void),
    libvlc_get_version: unsafe extern "C" fn() -> *const c_char,
    libvlc_new: unsafe extern "C" fn(c_int, *const *const c_char) -> *mut LibvlcInstance,
    libvlc_release: unsafe extern "C" fn(*mut LibvlcInstance),
    libvlc_media_new_path: unsafe extern "C" fn(*mut LibvlcInstance, *const c_char) -> *mut LibvlcMedia,
    libvlc_media_new_location: unsafe extern "C" fn(*mut LibvlcInstance, *const c_char) -> *mut LibvlcMedia,
    libvlc_media_add_option: unsafe extern "C" fn(*mut LibvlcMedia, *const c_char),
    libvlc_media_release: unsafe extern "C" fn(*mut LibvlcMedia),
    libvlc_media_get_meta: unsafe extern "C" fn(*mut LibvlcMedia, c_int) -> *mut c_char,
    libvlc_media_get_duration: unsafe extern "C" fn(*mut LibvlcMedia) -> i64,
    libvlc_media_player_new: unsafe extern "C" fn(*mut LibvlcInstance) -> *mut LibvlcMediaPlayer,
    libvlc_media_player_release: unsafe extern "C" fn(*mut LibvlcMediaPlayer),
    libvlc_media_player_set_media: unsafe extern "C" fn(*mut LibvlcMediaPlayer, *mut LibvlcMedia),
    libvlc_media_player_play: unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_int,
    libvlc_media_player_set_pause: unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_int),
    libvlc_media_player_stop: unsafe extern "C" fn(*mut LibvlcMediaPlayer),
    libvlc_media_player_is_playing: unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_int,
    libvlc_media_player_get_state: unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_int,
    libvlc_media_player_get_length: unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> i64,
    libvlc_media_player_get_time: unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> i64,
    libvlc_media_player_set_time: unsafe extern "C" fn(*mut LibvlcMediaPlayer, i64),
    libvlc_media_player_set_position: unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_float),
    libvlc_media_player_get_rate: unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_float,
    libvlc_media_player_set_rate: unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_float) -> c_int,
    libvlc_media_player_set_hwnd: unsafe extern "C" fn(*mut LibvlcMediaPlayer, *mut c_void),
    libvlc_video_set_mouse_input: unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_uint),
    libvlc_video_set_key_input: unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_uint),
    libvlc_video_set_callbacks: unsafe extern "C" fn(
        *mut LibvlcMediaPlayer,
        VideoLockCb,
        Option<VideoUnlockCb>,
        Option<VideoDisplayCb>,
        *mut c_void,
    ),
    libvlc_video_set_format_callbacks: unsafe extern "C" fn(
        *mut LibvlcMediaPlayer,
        VideoFormatCb,
        Option<VideoCleanupCb>,
    ),
    libvlc_audio_get_volume: unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_int,
    libvlc_audio_set_volume: unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_int) -> c_int,
    libvlc_audio_get_mute: unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_int,
    libvlc_audio_set_mute: unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_int),
    libvlc_audio_get_track: unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_int,
    libvlc_audio_set_track: unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_int) -> c_int,
    libvlc_audio_get_track_description:
        unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> *mut LibvlcTrackDescription,
    libvlc_audio_set_delay: unsafe extern "C" fn(*mut LibvlcMediaPlayer, i64) -> c_int,
    libvlc_video_get_spu: unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_int,
    libvlc_video_set_spu: unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_int) -> c_int,
    libvlc_video_get_spu_description:
        unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> *mut LibvlcTrackDescription,
    libvlc_video_set_subtitle_file: unsafe extern "C" fn(*mut LibvlcMediaPlayer, *const c_char) -> c_int,
    libvlc_video_set_spu_delay: unsafe extern "C" fn(*mut LibvlcMediaPlayer, i64) -> c_int,
    libvlc_track_description_list_release: unsafe extern "C" fn(*mut LibvlcTrackDescription),
    libvlc_video_set_crop_geometry: unsafe extern "C" fn(*mut LibvlcMediaPlayer, *const c_char),
    libvlc_video_set_aspect_ratio: unsafe extern "C" fn(*mut LibvlcMediaPlayer, *const c_char),
    libvlc_video_set_adjust_int: unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_uint, c_int),
    libvlc_video_set_adjust_float: unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_uint, c_float),
    libvlc_video_take_snapshot:
        unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_uint, *const c_char, c_uint, c_uint) -> c_int,
    libvlc_audio_equalizer_new: unsafe extern "C" fn() -> *mut LibvlcEqualizer,
    libvlc_audio_equalizer_new_from_preset: unsafe extern "C" fn(c_uint) -> *mut LibvlcEqualizer,
    libvlc_audio_equalizer_release: unsafe extern "C" fn(*mut LibvlcEqualizer),
    libvlc_audio_equalizer_get_preset_count: unsafe extern "C" fn() -> c_uint,
    libvlc_audio_equalizer_get_preset_name: unsafe extern "C" fn(c_uint) -> *const c_char,
    libvlc_audio_equalizer_set_preamp: unsafe extern "C" fn(*mut LibvlcEqualizer, c_float) -> c_int,
    libvlc_audio_equalizer_set_amp_at_index:
        unsafe extern "C" fn(*mut LibvlcEqualizer, c_float, c_uint) -> c_int,
    libvlc_audio_equalizer_get_preamp: unsafe extern "C" fn(*mut LibvlcEqualizer) -> c_float,
    libvlc_audio_equalizer_get_amp_at_index:
        unsafe extern "C" fn(*mut LibvlcEqualizer, c_uint) -> c_float,
    libvlc_media_player_set_equalizer:
        unsafe extern "C" fn(*mut LibvlcMediaPlayer, *mut LibvlcEqualizer) -> c_int,
}

fn find_vlc_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(env_dir) = std::env::var_os("VLC_LIB_DIR") {
        candidates.push(PathBuf::from(env_dir));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.to_path_buf());
        }
    }
    candidates.push(PathBuf::from(r"C:\Program Files\VideoLAN\VLC"));
    candidates.push(PathBuf::from(r"C:\Program Files (x86)\VideoLAN\VLC"));

    candidates
        .into_iter()
        .find(|dir| dir.join("libvlc.dll").is_file())
}

#[cfg(target_os = "windows")]
fn set_dll_search_dir(dir: &Path) {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    unsafe {
        SetDllDirectoryW(wide.as_ptr());
    }
}

#[cfg(not(target_os = "windows"))]
fn set_dll_search_dir(_dir: &Path) {}

impl VlcApi {
    unsafe fn load() -> Result<(Self, Option<PathBuf>), String> {
        let dir = find_vlc_dir();
        if let Some(ref d) = dir {
            set_dll_search_dir(d);
            let plugins = d.join("plugins");
            if plugins.is_dir() && std::env::var_os("VLC_PLUGIN_PATH").is_none() {
                unsafe {
                    std::env::set_var("VLC_PLUGIN_PATH", &plugins);
                }
            }
        }
        let dll_path = match &dir {
            Some(d) => d.join("libvlc.dll"),
            None => PathBuf::from("libvlc.dll"),
        };
        let lib = unsafe { Library::new(&dll_path) }
            .map_err(|e| format!("Failed to load {}: {e}", dll_path.display()))?;

        macro_rules! sym {
            ($name:ident, $ty:ty) => {
                unsafe {
                    *lib.get::<$ty>(concat!(stringify!($name), "\0").as_bytes())
                        .map_err(|e| format!("Missing symbol {}: {e}", stringify!($name)))?
                }
            };
        }

        let api = Self {
            libvlc_free: sym!(libvlc_free, unsafe extern "C" fn(*mut c_void)),
            libvlc_get_version: sym!(libvlc_get_version, unsafe extern "C" fn() -> *const c_char),
            libvlc_new: sym!(
                libvlc_new,
                unsafe extern "C" fn(c_int, *const *const c_char) -> *mut LibvlcInstance
            ),
            libvlc_release: sym!(libvlc_release, unsafe extern "C" fn(*mut LibvlcInstance)),
            libvlc_media_new_path: sym!(
                libvlc_media_new_path,
                unsafe extern "C" fn(*mut LibvlcInstance, *const c_char) -> *mut LibvlcMedia
            ),
            libvlc_media_new_location: sym!(
                libvlc_media_new_location,
                unsafe extern "C" fn(*mut LibvlcInstance, *const c_char) -> *mut LibvlcMedia
            ),
            libvlc_media_add_option: sym!(
                libvlc_media_add_option,
                unsafe extern "C" fn(*mut LibvlcMedia, *const c_char)
            ),
            libvlc_media_release: sym!(libvlc_media_release, unsafe extern "C" fn(*mut LibvlcMedia)),
            libvlc_media_get_meta: sym!(
                libvlc_media_get_meta,
                unsafe extern "C" fn(*mut LibvlcMedia, c_int) -> *mut c_char
            ),
            libvlc_media_get_duration: sym!(
                libvlc_media_get_duration,
                unsafe extern "C" fn(*mut LibvlcMedia) -> i64
            ),
            libvlc_media_player_new: sym!(
                libvlc_media_player_new,
                unsafe extern "C" fn(*mut LibvlcInstance) -> *mut LibvlcMediaPlayer
            ),
            libvlc_media_player_release: sym!(
                libvlc_media_player_release,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer)
            ),
            libvlc_media_player_set_media: sym!(
                libvlc_media_player_set_media,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, *mut LibvlcMedia)
            ),
            libvlc_media_player_play: sym!(
                libvlc_media_player_play,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_int
            ),
            libvlc_media_player_set_pause: sym!(
                libvlc_media_player_set_pause,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_int)
            ),
            libvlc_media_player_stop: sym!(
                libvlc_media_player_stop,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer)
            ),
            libvlc_media_player_is_playing: sym!(
                libvlc_media_player_is_playing,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_int
            ),
            libvlc_media_player_get_state: sym!(
                libvlc_media_player_get_state,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_int
            ),
            libvlc_media_player_get_length: sym!(
                libvlc_media_player_get_length,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> i64
            ),
            libvlc_media_player_get_time: sym!(
                libvlc_media_player_get_time,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> i64
            ),
            libvlc_media_player_set_time: sym!(
                libvlc_media_player_set_time,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, i64)
            ),
            libvlc_media_player_set_position: sym!(
                libvlc_media_player_set_position,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_float)
            ),
            libvlc_media_player_get_rate: sym!(
                libvlc_media_player_get_rate,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_float
            ),
            libvlc_media_player_set_rate: sym!(
                libvlc_media_player_set_rate,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_float) -> c_int
            ),
            libvlc_media_player_set_hwnd: sym!(
                libvlc_media_player_set_hwnd,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, *mut c_void)
            ),
            libvlc_video_set_mouse_input: sym!(
                libvlc_video_set_mouse_input,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_uint)
            ),
            libvlc_video_set_key_input: sym!(
                libvlc_video_set_key_input,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_uint)
            ),
            libvlc_video_set_callbacks: sym!(
                libvlc_video_set_callbacks,
                unsafe extern "C" fn(
                    *mut LibvlcMediaPlayer,
                    VideoLockCb,
                    Option<VideoUnlockCb>,
                    Option<VideoDisplayCb>,
                    *mut c_void,
                )
            ),
            libvlc_video_set_format_callbacks: sym!(
                libvlc_video_set_format_callbacks,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, VideoFormatCb, Option<VideoCleanupCb>)
            ),
            libvlc_audio_get_volume: sym!(
                libvlc_audio_get_volume,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_int
            ),
            libvlc_audio_set_volume: sym!(
                libvlc_audio_set_volume,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_int) -> c_int
            ),
            libvlc_audio_get_mute: sym!(
                libvlc_audio_get_mute,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_int
            ),
            libvlc_audio_set_mute: sym!(
                libvlc_audio_set_mute,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_int)
            ),
            libvlc_audio_get_track: sym!(
                libvlc_audio_get_track,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_int
            ),
            libvlc_audio_set_track: sym!(
                libvlc_audio_set_track,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_int) -> c_int
            ),
            libvlc_audio_get_track_description: sym!(
                libvlc_audio_get_track_description,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> *mut LibvlcTrackDescription
            ),
            libvlc_audio_set_delay: sym!(
                libvlc_audio_set_delay,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, i64) -> c_int
            ),
            libvlc_video_get_spu: sym!(
                libvlc_video_get_spu,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> c_int
            ),
            libvlc_video_set_spu: sym!(
                libvlc_video_set_spu,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_int) -> c_int
            ),
            libvlc_video_get_spu_description: sym!(
                libvlc_video_get_spu_description,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer) -> *mut LibvlcTrackDescription
            ),
            libvlc_video_set_subtitle_file: sym!(
                libvlc_video_set_subtitle_file,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, *const c_char) -> c_int
            ),
            libvlc_video_set_spu_delay: sym!(
                libvlc_video_set_spu_delay,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, i64) -> c_int
            ),
            libvlc_track_description_list_release: sym!(
                libvlc_track_description_list_release,
                unsafe extern "C" fn(*mut LibvlcTrackDescription)
            ),
            libvlc_video_set_crop_geometry: sym!(
                libvlc_video_set_crop_geometry,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, *const c_char)
            ),
            libvlc_video_set_aspect_ratio: sym!(
                libvlc_video_set_aspect_ratio,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, *const c_char)
            ),
            libvlc_video_set_adjust_int: sym!(
                libvlc_video_set_adjust_int,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_uint, c_int)
            ),
            libvlc_video_set_adjust_float: sym!(
                libvlc_video_set_adjust_float,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_uint, c_float)
            ),
            libvlc_video_take_snapshot: sym!(
                libvlc_video_take_snapshot,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, c_uint, *const c_char, c_uint, c_uint) -> c_int
            ),
            libvlc_audio_equalizer_new: sym!(
                libvlc_audio_equalizer_new,
                unsafe extern "C" fn() -> *mut LibvlcEqualizer
            ),
            libvlc_audio_equalizer_new_from_preset: sym!(
                libvlc_audio_equalizer_new_from_preset,
                unsafe extern "C" fn(c_uint) -> *mut LibvlcEqualizer
            ),
            libvlc_audio_equalizer_release: sym!(
                libvlc_audio_equalizer_release,
                unsafe extern "C" fn(*mut LibvlcEqualizer)
            ),
            libvlc_audio_equalizer_get_preset_count: sym!(
                libvlc_audio_equalizer_get_preset_count,
                unsafe extern "C" fn() -> c_uint
            ),
            libvlc_audio_equalizer_get_preset_name: sym!(
                libvlc_audio_equalizer_get_preset_name,
                unsafe extern "C" fn(c_uint) -> *const c_char
            ),
            libvlc_audio_equalizer_set_preamp: sym!(
                libvlc_audio_equalizer_set_preamp,
                unsafe extern "C" fn(*mut LibvlcEqualizer, c_float) -> c_int
            ),
            libvlc_audio_equalizer_set_amp_at_index: sym!(
                libvlc_audio_equalizer_set_amp_at_index,
                unsafe extern "C" fn(*mut LibvlcEqualizer, c_float, c_uint) -> c_int
            ),
            libvlc_audio_equalizer_get_preamp: sym!(
                libvlc_audio_equalizer_get_preamp,
                unsafe extern "C" fn(*mut LibvlcEqualizer) -> c_float
            ),
            libvlc_audio_equalizer_get_amp_at_index: sym!(
                libvlc_audio_equalizer_get_amp_at_index,
                unsafe extern "C" fn(*mut LibvlcEqualizer, c_uint) -> c_float
            ),
            libvlc_media_player_set_equalizer: sym!(
                libvlc_media_player_set_equalizer,
                unsafe extern "C" fn(*mut LibvlcMediaPlayer, *mut LibvlcEqualizer) -> c_int
            ),
            _lib: lib,
        };
        Ok((api, dir))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubtitleStyle {
    pub font: String,
    pub text_color: String,
    pub text_opacity: i32,
    pub bold: bool,
    pub outline_color: String,
    pub outline_thickness: i32,
    pub bg_color: String,
    pub bg_opacity: i32,
    pub shadow_opacity: i32,
    pub text_scale: i32,
    pub margin: i32,
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        Self {
            font: "Arial".to_string(),
            text_color: "#FFFFFF".to_string(),
            text_opacity: 100,
            bold: false,
            outline_color: "#000000".to_string(),
            outline_thickness: 4,
            bg_color: "#000000".to_string(),
            bg_opacity: 0,
            shadow_opacity: 50,
            text_scale: 100,
            margin: 0,
        }
    }
}

pub fn parse_hex_rgb(raw: &str) -> u32 {
    let hex = raw.trim().trim_start_matches('#');
    if hex.len() == 6 {
        if let Ok(v) = u32::from_str_radix(hex, 16) {
            return v & 0x00FF_FFFF;
        }
    }
    0x00FF_FFFF
}

pub fn pct_to_u8(pct: i32) -> u8 {
    ((pct.clamp(0, 100) as f32) * 2.55).round() as u8
}

impl SubtitleStyle {
    pub fn to_instance_options(&self) -> Vec<String> {
        let mut opts = Vec::with_capacity(12);
        let font = self.font.trim();
        if !font.is_empty() {
            opts.push(format!("--freetype-font={font}"));
        }
        opts.push(format!("--freetype-color={}", parse_hex_rgb(&self.text_color)));
        opts.push(format!("--freetype-opacity={}", pct_to_u8(self.text_opacity)));
        opts.push(if self.bold {
            "--freetype-bold".to_string()
        } else {
            "--no-freetype-bold".to_string()
        });
        let outline_thick = self.outline_thickness.clamp(0, 50);
        opts.push(format!("--freetype-outline-color={}", parse_hex_rgb(&self.outline_color)));
        opts.push(format!("--freetype-outline-thickness={outline_thick}"));
        opts.push(format!(
            "--freetype-outline-opacity={}",
            if outline_thick == 0 { 0 } else { 255 }
        ));
        opts.push(format!("--freetype-background-color={}", parse_hex_rgb(&self.bg_color)));
        opts.push(format!("--freetype-background-opacity={}", pct_to_u8(self.bg_opacity)));
        opts.push(format!("--freetype-shadow-opacity={}", pct_to_u8(self.shadow_opacity)));
        opts.push(format!("--sub-text-scale={}", self.text_scale.clamp(50, 250)));
        opts.push(format!("--sub-margin={}", self.margin.clamp(0, 200)));
        opts
    }
}

pub struct VlcEngine {
    api: VlcApi,
    instance: *mut LibvlcInstance,
    player: *mut LibvlcMediaPlayer,
    eq: *mut LibvlcEqualizer,
    pub frame_hub: Arc<FrameHub>,
    pub using_hwnd: bool,
    attached_hwnd: isize,
    vmem_enabled: bool,
    pub version: String,
    pub dll_dir: Option<PathBuf>,
    pub hw_accel: bool,
    pub plugin_count: usize,
    pub file_caching_ms: u32,
    pub network_caching_ms: u32,
    pub sub_autodetect_fuzzy: u32,
    pub embedded_sub_format: bool,
    pub sub_style: SubtitleStyle,
    applied_sub_style: SubtitleStyle,
    active_recording: Option<PathBuf>,
}

unsafe impl Send for VlcEngine {}

unsafe fn create_instance_and_player(
    api: &VlcApi,
    hw_accel: bool,
    sub_style: &SubtitleStyle,
) -> Result<(*mut LibvlcInstance, *mut LibvlcMediaPlayer), String> {
    let mut args_c: Vec<CString> = vec![
        CString::new("--no-video-title-show").unwrap(),
        CString::new("--quiet").unwrap(),
        CString::new("--video-filter=adjust").unwrap(),
    ];
    if !hw_accel {
        args_c.push(CString::new("--avcodec-hw=none").unwrap());
    }
    for opt in sub_style.to_instance_options() {
        if let Ok(c) = CString::new(opt) {
            args_c.push(c);
        }
    }
    let arg_ptrs: Vec<*const c_char> = args_c.iter().map(|s| s.as_ptr()).collect();
    let instance = unsafe { (api.libvlc_new)(arg_ptrs.len() as c_int, arg_ptrs.as_ptr()) };
    if instance.is_null() {
        return Err("libvlc_new returned null (missing plugins directory?)".to_string());
    }
    let player = unsafe { (api.libvlc_media_player_new)(instance) };
    if player.is_null() {
        unsafe { (api.libvlc_release)(instance) };
        return Err("libvlc_media_player_new returned null".to_string());
    }
    Ok((instance, player))
}

impl VlcEngine {
    #[cfg(test)]
    pub fn try_new() -> Result<Self, String> {
        Self::try_new_with_options(true, &SubtitleStyle::default())
    }

    #[allow(dead_code)]
    pub fn try_new_with_hw(hw_accel: bool) -> Result<Self, String> {
        Self::try_new_with_options(hw_accel, &SubtitleStyle::default())
    }

    pub fn try_new_with_options(
        hw_accel: bool,
        sub_style: &SubtitleStyle,
    ) -> Result<Self, String> {
        unsafe {
            let (api, dll_dir) = VlcApi::load()?;
            let (instance, player) = create_instance_and_player(&api, hw_accel, sub_style)?;

            let frame_hub = Arc::new(FrameHub::new());
            let ver_ptr = (api.libvlc_get_version)();
            let version = if ver_ptr.is_null() {
                "unknown".to_string()
            } else {
                CStr::from_ptr(ver_ptr).to_string_lossy().into_owned()
            };
            let plugin_count = dll_dir
                .as_ref()
                .map(|d| count_plugin_dlls(&d.join("plugins")))
                .unwrap_or(0);

            Ok(Self {
                api,
                instance,
                player,
                eq: ptr::null_mut(),
                frame_hub,
                using_hwnd: false,
                attached_hwnd: 0,
                vmem_enabled: false,
                version,
                dll_dir,
                hw_accel,
                plugin_count,
                file_caching_ms: 300,
                network_caching_ms: 1000,
                sub_autodetect_fuzzy: 2,
                embedded_sub_format: sub_style.bold,
                sub_style: sub_style.clone(),
                applied_sub_style: sub_style.clone(),
                active_recording: None,
            })
        }
    }

    pub fn effective_sub_style(&self) -> SubtitleStyle {
        let mut style = self.sub_style.clone();
        style.bold = self.embedded_sub_format;
        style
    }

    pub fn rebuild_instance_for_subtitle_style(
        &mut self,
        sub_style: SubtitleStyle,
    ) -> Result<(), String> {
        self.sub_style = sub_style.clone();
        self.embedded_sub_format = sub_style.bold;
        if self.applied_sub_style == sub_style {
            return Ok(());
        }
        unsafe {
            let (new_instance, new_player) =
                create_instance_and_player(&self.api, self.hw_accel, &sub_style)?;
            if self.attached_hwnd != 0 {
                (self.api.libvlc_media_player_set_hwnd)(
                    new_player,
                    self.attached_hwnd as *mut c_void,
                );
                (self.api.libvlc_video_set_mouse_input)(new_player, 0);
                (self.api.libvlc_video_set_key_input)(new_player, 0);
            } else if self.vmem_enabled {
                let hub_ptr = Arc::as_ptr(&self.frame_hub) as *mut c_void;
                (self.api.libvlc_video_set_callbacks)(
                    new_player,
                    video_lock_cb,
                    Some(video_unlock_cb),
                    Some(video_display_cb),
                    hub_ptr,
                );
                (self.api.libvlc_video_set_format_callbacks)(
                    new_player,
                    video_setup_cb,
                    Some(video_cleanup_cb),
                );
            }

            let old_eq = self.eq;
            let old_player = self.player;
            let old_instance = self.instance;
            (self.api.libvlc_media_player_stop)(old_player);
            if !old_eq.is_null() {
                (self.api.libvlc_audio_equalizer_release)(old_eq);
            }
            (self.api.libvlc_media_player_release)(old_player);
            (self.api.libvlc_release)(old_instance);

            self.eq = ptr::null_mut();
            self.instance = new_instance;
            self.player = new_player;
            self.applied_sub_style = sub_style;
            self.active_recording = None;
        }
        Ok(())
    }

    pub fn attach_hwnd(&mut self, hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        unsafe {
            (self.api.libvlc_media_player_set_hwnd)(self.player, hwnd as *mut c_void);
            (self.api.libvlc_video_set_mouse_input)(self.player, 0);
            (self.api.libvlc_video_set_key_input)(self.player, 0);
        }
        self.attached_hwnd = hwnd;
        self.using_hwnd = true;
    }

    #[allow(dead_code)]
    pub fn enable_vmem_fallback(&mut self) {
        if self.using_hwnd {
            return;
        }
        let hub_ptr = Arc::as_ptr(&self.frame_hub) as *mut c_void;
        unsafe {
            (self.api.libvlc_video_set_callbacks)(
                self.player,
                video_lock_cb,
                Some(video_unlock_cb),
                Some(video_display_cb),
                hub_ptr,
            );
            (self.api.libvlc_video_set_format_callbacks)(
                self.player,
                video_setup_cb,
                Some(video_cleanup_cb),
            );
        }
        self.vmem_enabled = true;
    }

    pub fn open_path(&mut self, path: &Path) -> Result<(String, String, i64), String> {
        self.open_path_inner(path, None, 0)
    }

    pub fn open_path_with_record(
        &mut self,
        path: &Path,
        record_to: Option<&Path>,
        start_ms: i64,
    ) -> Result<(String, String, i64), String> {
        self.open_path_inner(path, record_to, start_ms)
    }

    fn open_path_inner(
        &mut self,
        path: &Path,
        record_to: Option<&Path>,
        start_ms: i64,
    ) -> Result<(String, String, i64), String> {
        let desired_style = self.effective_sub_style();
        if self.applied_sub_style != desired_style {
            let _ = self.rebuild_instance_for_subtitle_style(desired_style);
        }
        let s = path.to_string_lossy();
        let cstr = CString::new(s.as_ref()).map_err(|e| e.to_string())?;
        unsafe {
            let media = (self.api.libvlc_media_new_path)(self.instance, cstr.as_ptr());
            if media.is_null() {
                return Err(format!("Could not open {}", path.display()));
            }
            self.apply_media_options(media, false, record_to, start_ms);
            let title = self.read_meta(media, 0).unwrap_or_else(|| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Media")
                    .to_string()
            });
            let artist = self.read_meta(media, 1).unwrap_or_default();
            let dur = (self.api.libvlc_media_get_duration)(media);
            self.frame_hub.clear();
            (self.api.libvlc_media_player_set_media)(self.player, media);
            (self.api.libvlc_media_release)(media);
            let rc = (self.api.libvlc_media_player_play)(self.player);
            if rc != 0 {
                return Err("libvlc_media_player_play failed".to_string());
            }
            self.active_recording = record_to.map(PathBuf::from);
            Ok((title, artist, dur.max(0)))
        }
    }

    pub fn open_url(&mut self, url: &str) -> Result<(), String> {
        self.open_url_with_record(url, None)
    }

    pub fn open_url_with_record(&mut self, url: &str, record_to: Option<&Path>) -> Result<(), String> {
        let desired_style = self.effective_sub_style();
        if self.applied_sub_style != desired_style {
            let _ = self.rebuild_instance_for_subtitle_style(desired_style);
        }
        let cstr = CString::new(url.trim()).map_err(|e| e.to_string())?;
        unsafe {
            let media = (self.api.libvlc_media_new_location)(self.instance, cstr.as_ptr());
            if media.is_null() {
                return Err(format!("Invalid stream URL: {url}"));
            }
            self.apply_media_options(media, true, record_to, 0);
            self.frame_hub.clear();
            (self.api.libvlc_media_player_set_media)(self.player, media);
            (self.api.libvlc_media_release)(media);
            let rc = (self.api.libvlc_media_player_play)(self.player);
            if rc != 0 {
                return Err("Failed to start stream playback".to_string());
            }
            self.active_recording = record_to.map(PathBuf::from);
            Ok(())
        }
    }

    pub fn recording_path(&self) -> Option<&Path> {
        self.active_recording.as_deref()
    }

    pub fn clear_recording(&mut self) {
        self.active_recording = None;
    }

    unsafe fn apply_media_options(
        &self,
        media: *mut LibvlcMedia,
        is_network: bool,
        record_to: Option<&Path>,
        start_ms: i64,
    ) {
        let cache_opt = if is_network {
            format!(":network-caching={}", self.network_caching_ms.clamp(100, 10_000))
        } else {
            format!(":file-caching={}", self.file_caching_ms.clamp(50, 10_000))
        };
        if let Ok(c) = CString::new(cache_opt) {
            unsafe { (self.api.libvlc_media_add_option)(media, c.as_ptr()) };
        }
        if start_ms > 500 {
            let sec = (start_ms as f64) / 1000.0;
            if let Ok(c) = CString::new(format!(":start-time={sec:.3}")) {
                unsafe { (self.api.libvlc_media_add_option)(media, c.as_ptr()) };
            }
        }
        if self.sub_autodetect_fuzzy == 0 {
            for opt in [":no-sub-autodetect-file", ":sub-autodetect-fuzzy=0"] {
                if let Ok(c) = CString::new(opt) {
                    unsafe { (self.api.libvlc_media_add_option)(media, c.as_ptr()) };
                }
            }
        } else {
            for opt in [
                ":sub-autodetect-file".to_string(),
                format!(":sub-autodetect-fuzzy={}", self.sub_autodetect_fuzzy.clamp(1, 4)),
            ] {
                if let Ok(c) = CString::new(opt) {
                    unsafe { (self.api.libvlc_media_add_option)(media, c.as_ptr()) };
                }
            }
        }
        // Note: VLC 3.0.21 libfreetype reads subtitle style flags from libvlc_new instance args,
        // not per-media options; `rebuild_instance_for_subtitle_style` handles updates cleanly.
        if let Some(dst) = record_to {
            let fwd = dst.to_string_lossy().replace('\\', "/").replace('"', "\\\"");
            let sout = format!(
                ":sout=#duplicate{{dst=display,dst=std{{access=file,mux=mkv,dst=\"{fwd}\"}}}}"
            );
            if let Ok(c) = CString::new(sout) {
                unsafe { (self.api.libvlc_media_add_option)(media, c.as_ptr()) };
            }
            if let Ok(c) = CString::new(":sout-keep") {
                unsafe { (self.api.libvlc_media_add_option)(media, c.as_ptr()) };
            }
        }
    }

    unsafe fn read_meta(&self, media: *mut LibvlcMedia, meta_id: c_int) -> Option<String> {
        unsafe {
            let p = (self.api.libvlc_media_get_meta)(media, meta_id);
            if p.is_null() {
                None
            } else {
                let s = CStr::from_ptr(p).to_string_lossy().trim().to_string();
                (self.api.libvlc_free)(p as *mut c_void);
                if s.is_empty() { None } else { Some(s) }
            }
        }
    }

    pub fn play(&self) {
        if self.state() == PlaybackState::Ended {
            self.stop();
        }
        unsafe {
            (self.api.libvlc_media_player_set_pause)(self.player, 0);
            (self.api.libvlc_media_player_play)(self.player);
        }
    }

    pub fn pause(&self) {
        unsafe {
            (self.api.libvlc_media_player_set_pause)(self.player, 1);
        }
    }

    pub fn toggle_play_pause(&self) -> bool {
        if self.is_playing() {
            self.pause();
            false
        } else {
            self.play();
            true
        }
    }

    pub fn stop(&self) {
        unsafe {
            (self.api.libvlc_media_player_stop)(self.player);
        }
        self.frame_hub.clear();
    }

    pub fn is_playing(&self) -> bool {
        unsafe { (self.api.libvlc_media_player_is_playing)(self.player) != 0 }
    }

    pub fn state(&self) -> PlaybackState {
        let st = unsafe { (self.api.libvlc_media_player_get_state)(self.player) };
        match st {
            1 => PlaybackState::Opening,
            2 => PlaybackState::Buffering,
            3 => PlaybackState::Playing,
            4 => PlaybackState::Paused,
            5 => PlaybackState::Stopped,
            6 => PlaybackState::Ended,
            7 => PlaybackState::Error,
            _ => PlaybackState::Idle,
        }
    }

    pub fn time_ms(&self) -> i64 {
        unsafe { (self.api.libvlc_media_player_get_time)(self.player).max(0) }
    }

    pub fn length_ms(&self) -> i64 {
        unsafe { (self.api.libvlc_media_player_get_length)(self.player).max(0) }
    }

    pub fn set_time_ms(&self, ms: i64) {
        unsafe {
            (self.api.libvlc_media_player_set_time)(self.player, ms.max(0));
        }
    }

    pub fn set_position(&self, pos: f32) {
        unsafe {
            (self.api.libvlc_media_player_set_position)(self.player, pos.clamp(0.0, 1.0));
        }
    }

    pub fn skip_seconds(&self, delta_sec: i64) {
        let len = self.length_ms();
        let next = (self.time_ms() + delta_sec * 1000).clamp(0, len.max(0));
        self.set_time_ms(next);
    }

    #[allow(dead_code)]
    pub fn rate(&self) -> f32 {
        unsafe { (self.api.libvlc_media_player_get_rate)(self.player) }
    }

    pub fn set_rate(&self, rate: f32) {
        unsafe {
            (self.api.libvlc_media_player_set_rate)(self.player, rate.clamp(0.25, 4.0));
        }
    }

    #[allow(dead_code)]
    pub fn volume(&self) -> i32 {
        unsafe { (self.api.libvlc_audio_get_volume)(self.player).clamp(0, 100) }
    }

    pub fn set_volume(&self, vol: i32) {
        unsafe {
            (self.api.libvlc_audio_set_volume)(self.player, vol.clamp(0, 100));
        }
    }

    pub fn is_muted(&self) -> bool {
        unsafe { (self.api.libvlc_audio_get_mute)(self.player) > 0 }
    }

    pub fn set_mute(&self, mute: bool) {
        unsafe {
            (self.api.libvlc_audio_set_mute)(self.player, if mute { 1 } else { 0 });
        }
    }

    pub fn audio_tracks(&self) -> (i32, Vec<TrackInfo>) {
        unsafe {
            let current = (self.api.libvlc_audio_get_track)(self.player);
            let head = (self.api.libvlc_audio_get_track_description)(self.player);
            let list = collect_tracks(head);
            if !head.is_null() {
                (self.api.libvlc_track_description_list_release)(head);
            }
            (current, list)
        }
    }

    pub fn set_audio_track(&self, id: i32) -> bool {
        unsafe { (self.api.libvlc_audio_set_track)(self.player, id) == 0 }
    }

    pub fn subtitle_tracks(&self) -> (i32, Vec<TrackInfo>) {
        unsafe {
            let current = (self.api.libvlc_video_get_spu)(self.player);
            let head = (self.api.libvlc_video_get_spu_description)(self.player);
            let mut list = collect_tracks(head);
            if !head.is_null() {
                (self.api.libvlc_track_description_list_release)(head);
            }
            for tr in &mut list {
                tr.name = clean_track_name(&tr.name);
            }
            (current, list)
        }
    }

    pub fn set_subtitle_track(&self, id: i32) -> bool {
        unsafe { (self.api.libvlc_video_set_spu)(self.player, id) == 0 }
    }

    pub fn add_subtitle_file(&self, path: &Path) -> bool {
        let Ok(cstr) = CString::new(path.to_string_lossy().as_ref()) else {
            return false;
        };
        unsafe { (self.api.libvlc_video_set_subtitle_file)(self.player, cstr.as_ptr()) != 0 }
    }

    pub fn set_audio_delay_ms(&self, ms: i64) {
        unsafe {
            (self.api.libvlc_audio_set_delay)(self.player, ms * 1000);
        }
    }

    pub fn set_subtitle_delay_ms(&self, ms: i64) {
        unsafe {
            (self.api.libvlc_video_set_spu_delay)(self.player, ms * 1000);
        }
    }

    pub fn set_crop(&self, ratio: &str) {
        let ptr_val = if ratio.is_empty() || ratio.eq_ignore_ascii_case("default") {
            None
        } else {
            CString::new(ratio).ok()
        };
        unsafe {
            (self.api.libvlc_video_set_crop_geometry)(
                self.player,
                ptr_val.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
            );
        }
    }

    pub fn set_aspect_ratio(&self, ratio: &str) {
        let ptr_val = if ratio.is_empty() || ratio.eq_ignore_ascii_case("default") {
            None
        } else {
            CString::new(ratio).ok()
        };
        unsafe {
            (self.api.libvlc_video_set_aspect_ratio)(
                self.player,
                ptr_val.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
            );
        }
    }

    pub fn set_video_adjust(
        &self,
        enabled: bool,
        contrast: f32,
        brightness: f32,
        hue: i32,
        saturation: f32,
        gamma: f32,
    ) {
        unsafe {
            (self.api.libvlc_video_set_adjust_int)(self.player, 0, if enabled { 1 } else { 0 });
            if enabled {
                (self.api.libvlc_video_set_adjust_float)(self.player, 1, contrast);
                (self.api.libvlc_video_set_adjust_float)(self.player, 2, brightness);
                (self.api.libvlc_video_set_adjust_float)(self.player, 3, hue as f32);
                (self.api.libvlc_video_set_adjust_float)(self.player, 4, saturation);
                (self.api.libvlc_video_set_adjust_float)(self.player, 5, gamma);
            } else {
                (self.api.libvlc_video_set_adjust_float)(self.player, 1, 1.0);
                (self.api.libvlc_video_set_adjust_float)(self.player, 2, 1.0);
                (self.api.libvlc_video_set_adjust_float)(self.player, 3, 0.0);
                (self.api.libvlc_video_set_adjust_float)(self.player, 4, 1.0);
                (self.api.libvlc_video_set_adjust_float)(self.player, 5, 1.0);
            }
        }
    }

    pub fn take_snapshot(&self, output_path: &Path) -> bool {
        let Ok(cstr) = CString::new(output_path.to_string_lossy().as_ref()) else {
            return false;
        };
        unsafe { (self.api.libvlc_video_take_snapshot)(self.player, 0, cstr.as_ptr(), 0, 0) == 0 }
    }

    pub fn equalizer_presets(&self) -> Vec<String> {
        unsafe {
            let count = (self.api.libvlc_audio_equalizer_get_preset_count)();
            (0..count)
                .map(|i| {
                    let p = (self.api.libvlc_audio_equalizer_get_preset_name)(i);
                    if p.is_null() {
                        format!("Preset {i}")
                    } else {
                        CStr::from_ptr(p).to_string_lossy().into_owned()
                    }
                })
                .collect()
        }
    }

    pub fn equalizer_preset_values(&self, preset_idx: u32) -> (f32, [f32; 10]) {
        unsafe {
            let eq = (self.api.libvlc_audio_equalizer_new_from_preset)(preset_idx);
            if eq.is_null() {
                return (12.0, [0.0; 10]);
            }
            let preamp = (self.api.libvlc_audio_equalizer_get_preamp)(eq);
            let mut bands = [0.0f32; 10];
            for (i, slot) in bands.iter_mut().enumerate() {
                *slot = (self.api.libvlc_audio_equalizer_get_amp_at_index)(eq, i as c_uint);
            }
            (self.api.libvlc_audio_equalizer_release)(eq);
            (preamp, bands)
        }
    }

    pub fn apply_equalizer(&mut self, enabled: bool, preamp: f32, bands: &[f32; 10]) {
        unsafe {
            if !enabled {
                (self.api.libvlc_media_player_set_equalizer)(self.player, ptr::null_mut());
                return;
            }
            if self.eq.is_null() {
                self.eq = (self.api.libvlc_audio_equalizer_new)();
            }
            if !self.eq.is_null() {
                (self.api.libvlc_audio_equalizer_set_preamp)(self.eq, preamp.clamp(-20.0, 20.0));
                for (idx, &amp) in bands.iter().enumerate() {
                    (self.api.libvlc_audio_equalizer_set_amp_at_index)(
                        self.eq,
                        amp.clamp(-20.0, 20.0),
                        idx as c_uint,
                    );
                }
                (self.api.libvlc_media_player_set_equalizer)(self.player, self.eq);
            }
        }
    }
}

impl Drop for VlcEngine {
    fn drop(&mut self) {
        unsafe {
            (self.api.libvlc_media_player_stop)(self.player);
            if !self.eq.is_null() {
                (self.api.libvlc_audio_equalizer_release)(self.eq);
            }
            (self.api.libvlc_media_player_release)(self.player);
            (self.api.libvlc_release)(self.instance);
        }
    }
}

fn count_plugin_dlls(dir: &Path) -> usize {
    let mut total = 0usize;
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            total += count_plugin_dlls(&p);
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("dll"))
        {
            total += 1;
        }
    }
    total
}

fn clean_track_name(raw: &str) -> String {
    if let (Some(start), Some(end)) = (raw.find('['), raw.rfind(']')) {
        if end > start + 1 {
            let inner = &raw[start + 1..end];
            if inner.contains('\\') || inner.contains('/') {
                let leaf = inner
                    .rsplit(['\\', '/'])
                    .find(|s| !s.is_empty())
                    .unwrap_or(inner);
                return format!("{}[{leaf}]{}", &raw[..start], &raw[end + 1..]);
            }
        }
    }
    raw.to_string()
}

unsafe fn collect_tracks(mut cur: *mut LibvlcTrackDescription) -> Vec<TrackInfo> {
    let mut out = Vec::new();
    unsafe {
        while !cur.is_null() {
            let name = if (*cur).psz_name.is_null() {
                format!("Track {}", (*cur).i_id)
            } else {
                CStr::from_ptr((*cur).psz_name).to_string_lossy().into_owned()
            };
            out.push(TrackInfo {
                id: (*cur).i_id,
                name,
            });
            cur = (*cur).p_next;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_directory_from_sidecar_track_names() {
        assert_eq!(
            clean_track_name(r"Track 1 - [gemini\antigravity\brain\abc\test_bars.srt]"),
            "Track 1 - [test_bars.srt]"
        );
        assert_eq!(clean_track_name("Track 2 - [English]"), "Track 2 - [English]");
        assert_eq!(clean_track_name("Disable"), "Disable");
    }

    #[test]
    fn records_media_via_sout_duplicate() {
        let mut engine = VlcEngine::try_new().expect("libvlc should load");
        engine.enable_vmem_fallback();
        let dir = std::env::temp_dir();
        let wav_path = dir.join("vlc_rec_src.wav");
        let rec_path = dir.join("vlc_rec_out.mkv");
        let _ = std::fs::remove_file(&rec_path);
        // 1-second 8kHz PCM WAV
        let sr: u32 = 8000;
        let ns: u32 = 8000;
        let db: u32 = ns * 2;
        let mut wav = Vec::with_capacity(44 + db as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + db).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&sr.to_le_bytes());
        wav.extend_from_slice(&(sr * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&db.to_le_bytes());
        wav.resize(44 + db as usize, 0);
        std::fs::write(&wav_path, &wav).unwrap();

        engine
            .open_path_with_record(&wav_path, Some(&rec_path), 0)
            .expect("recording open should succeed");
        std::thread::sleep(std::time::Duration::from_millis(700));
        engine.stop();
        std::thread::sleep(std::time::Duration::from_millis(150));
        let len = std::fs::metadata(&rec_path).map(|m| m.len()).unwrap_or(0);
        let _ = std::fs::remove_file(&wav_path);
        let _ = std::fs::remove_file(&rec_path);
        assert!(len > 0, "Expected recorded MKV output file to be non-empty, got {len} bytes");
    }

    #[test]
    fn loads_libvlc_and_equalizer_presets() {
        let mut engine = VlcEngine::try_new().expect("C:\\Program Files\\VideoLAN\\VLC\\libvlc.dll should load");
        assert!(!engine.version.is_empty());
        let presets = engine.equalizer_presets();
        assert!(!presets.is_empty(), "Expected libVLC equalizer presets");
        let (preamp, bands) = engine.equalizer_preset_values(0);
        engine.apply_equalizer(true, preamp, &bands);
        engine.apply_equalizer(false, preamp, &bands);
    }

    #[test]
    fn plays_generated_wav_and_reports_state() {
        let mut engine = VlcEngine::try_new().expect("libvlc should load");
        // Write a tiny valid 16-bit mono 8kHz PCM WAV (0.5s silence) to temp
        let wav_path = std::env::temp_dir().join("vlc_rust_test_tone.wav");
        let sample_rate: u32 = 8000;
        let num_samples: u32 = 4000;
        let data_bytes: u32 = num_samples * 2;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&sample_rate.to_le_bytes());
        wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        wav.resize(44 + data_bytes as usize, 0);
        std::fs::write(&wav_path, &wav).unwrap();

        let (title, _, _) = engine.open_path(&wav_path).expect("open_path should succeed");
        assert!(!title.is_empty());
        std::thread::sleep(std::time::Duration::from_millis(120));
        assert_ne!(engine.state(), PlaybackState::Error);
        engine.stop();
        let _ = std::fs::remove_file(&wav_path);
    }

    #[test]
    fn switches_subtitle_tracks_on_video() {
        let mut engine = VlcEngine::try_new().expect("libvlc should load");
        engine.enable_vmem_fallback();
        // Tiny 1-second 64x64 I420 AVI
        let w = 64u32;
        let h = 64u32;
        let fps = 10u32;
        let nframes = 20u32;
        let frame_size = w * h * 3 / 2;
        let mut movi_payload = Vec::new();
        let mut idx = Vec::new();
        let mut off = 4u32;
        let frame = vec![128u8; frame_size as usize];
        for _ in 0..nframes {
            movi_payload.extend_from_slice(b"00db");
            movi_payload.extend_from_slice(&frame_size.to_le_bytes());
            movi_payload.extend_from_slice(&frame);
            idx.extend_from_slice(b"00db");
            idx.extend_from_slice(&0x10u32.to_le_bytes());
            idx.extend_from_slice(&off.to_le_bytes());
            idx.extend_from_slice(&frame_size.to_le_bytes());
            off += 8 + frame_size;
        }
        let mut avih = Vec::new();
        for v in [100_000u32, w * fps * 3 / 2, 0, 0x10, nframes, 0, 1, frame_size, w, h, 0, 0, 0, 0] {
            avih.extend_from_slice(&v.to_le_bytes());
        }
        let mut strh = Vec::new();
        strh.extend_from_slice(b"vidsI420");
        strh.extend_from_slice(&0u32.to_le_bytes());
        strh.extend_from_slice(&0u16.to_le_bytes());
        strh.extend_from_slice(&0u16.to_le_bytes());
        for v in [0u32, 1, fps, 0, nframes, frame_size, 0, 0] {
            strh.extend_from_slice(&v.to_le_bytes());
        }
        for v in [0i16, 0, w as i16, h as i16] {
            strh.extend_from_slice(&v.to_le_bytes());
        }
        let mut strf = Vec::new();
        for v in [40u32, w, h] { strf.extend_from_slice(&v.to_le_bytes()); }
        strf.extend_from_slice(&1u16.to_le_bytes());
        strf.extend_from_slice(&12u16.to_le_bytes());
        strf.extend_from_slice(b"I420");
        for v in [frame_size, 0, 0, 0, 0] { strf.extend_from_slice(&v.to_le_bytes()); }
        let chunk = |cid: &[u8; 4], data: &[u8]| -> Vec<u8> {
            let mut out = cid.to_vec();
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(data);
            out
        };
        let list = |lt: &[u8; 4], data: &[u8]| -> Vec<u8> {
            let mut out = b"LIST".to_vec();
            out.extend_from_slice(&((4 + data.len()) as u32).to_le_bytes());
            out.extend_from_slice(lt);
            out.extend_from_slice(data);
            out
        };
        let mut strl_in = chunk(b"strh", &strh);
        strl_in.extend_from_slice(&chunk(b"strf", &strf));
        let mut hdrl_in = chunk(b"avih", &avih);
        hdrl_in.extend_from_slice(&list(b"strl", &strl_in));
        let hdrl = list(b"hdrl", &hdrl_in);
        let movi = list(b"movi", &movi_payload);
        let idx1 = chunk(b"idx1", &idx);
        let mut avi = b"RIFF".to_vec();
        avi.extend_from_slice(&((4 + hdrl.len() + movi.len() + idx1.len()) as u32).to_le_bytes());
        avi.extend_from_slice(b"AVI ");
        avi.extend_from_slice(&hdrl);
        avi.extend_from_slice(&movi);
        avi.extend_from_slice(&idx1);

        let dir = std::env::temp_dir();
        let avi_path = dir.join("vlc_sub_test.avi");
        let srt1 = dir.join("vlc_sub_test_1.srt");
        let srt2 = dir.join("vlc_sub_test_2.srt");
        std::fs::write(&avi_path, &avi).unwrap();
        std::fs::write(&srt1, "1\n00:00:00,000 --> 00:00:02,000\nEnglish Line\n").unwrap();
        std::fs::write(&srt2, "1\n00:00:00,000 --> 00:00:02,000\nSpanish Line\n").unwrap();

        engine.open_path(&avi_path).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(250));
        assert!(engine.add_subtitle_file(&srt1));
        assert!(engine.add_subtitle_file(&srt2));
        std::thread::sleep(std::time::Duration::from_millis(250));

        let (cur, list) = engine.subtitle_tracks();
        eprintln!("SUB_TRACKS cur={cur} list={list:?}");
        assert!(list.len() >= 3, "Expected Disable + 2 SRT tracks, got {list:?}");

        let target_id = list.last().unwrap().id;
        assert!(engine.set_subtitle_track(target_id));
        std::thread::sleep(std::time::Duration::from_millis(200));
        let (cur2, _) = engine.subtitle_tracks();
        eprintln!("SUB_TRACK_AFTER_SELECT cur2={cur2} expected={target_id}");
        assert_eq!(cur2, target_id);

        assert!(engine.set_subtitle_track(-1));
        std::thread::sleep(std::time::Duration::from_millis(150));
        let (cur3, _) = engine.subtitle_tracks();
        assert_eq!(cur3, -1);

        engine.stop();
        let _ = std::fs::remove_file(&avi_path);
        let _ = std::fs::remove_file(&srt1);
        let _ = std::fs::remove_file(&srt2);
    }

    fn build_solid_i420_avi(y: u8, u: u8, v: u8, fps: u32, nframes: u32) -> Vec<u8> {
        let w = 64u32;
        let h = 64u32;
        let y_len = (w * h) as usize;
        let uv_len = ((w / 2) * (h / 2)) as usize;
        let frame_size = (y_len + uv_len * 2) as u32;
        let mut frame = Vec::with_capacity(frame_size as usize);
        frame.resize(y_len, y);
        frame.resize(y_len + uv_len, u);
        frame.resize(y_len + uv_len * 2, v);

        let mut movi_payload = Vec::new();
        let mut idx = Vec::new();
        let mut off = 4u32;
        for _ in 0..nframes {
            movi_payload.extend_from_slice(b"00db");
            movi_payload.extend_from_slice(&frame_size.to_le_bytes());
            movi_payload.extend_from_slice(&frame);
            idx.extend_from_slice(b"00db");
            idx.extend_from_slice(&0x10u32.to_le_bytes());
            idx.extend_from_slice(&off.to_le_bytes());
            idx.extend_from_slice(&frame_size.to_le_bytes());
            off += 8 + frame_size;
        }
        let mut avih = Vec::new();
        for val in [1_000_000u32 / fps, w * fps * 3 / 2, 0, 0x10, nframes, 0, 1, frame_size, w, h, 0, 0, 0, 0] {
            avih.extend_from_slice(&val.to_le_bytes());
        }
        let mut strh = Vec::new();
        strh.extend_from_slice(b"vidsI420");
        strh.extend_from_slice(&0u32.to_le_bytes());
        strh.extend_from_slice(&0u16.to_le_bytes());
        strh.extend_from_slice(&0u16.to_le_bytes());
        for val in [0u32, 1, fps, 0, nframes, frame_size, 0, 0] {
            strh.extend_from_slice(&val.to_le_bytes());
        }
        for val in [0i16, 0, w as i16, h as i16] {
            strh.extend_from_slice(&val.to_le_bytes());
        }
        let mut strf = Vec::new();
        for val in [40u32, w, h] { strf.extend_from_slice(&val.to_le_bytes()); }
        strf.extend_from_slice(&1u16.to_le_bytes());
        strf.extend_from_slice(&12u16.to_le_bytes());
        strf.extend_from_slice(b"I420");
        for val in [frame_size, 0, 0, 0, 0] { strf.extend_from_slice(&val.to_le_bytes()); }
        let chunk = |cid: &[u8; 4], data: &[u8]| -> Vec<u8> {
            let mut out = cid.to_vec();
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(data);
            out
        };
        let list = |lt: &[u8; 4], data: &[u8]| -> Vec<u8> {
            let mut out = b"LIST".to_vec();
            out.extend_from_slice(&((4 + data.len()) as u32).to_le_bytes());
            out.extend_from_slice(lt);
            out.extend_from_slice(data);
            out
        };
        let mut strl_in = chunk(b"strh", &strh);
        strl_in.extend_from_slice(&chunk(b"strf", &strf));
        let mut hdrl_in = chunk(b"avih", &avih);
        hdrl_in.extend_from_slice(&list(b"strl", &strl_in));
        let hdrl = list(b"hdrl", &hdrl_in);
        let movi = list(b"movi", &movi_payload);
        let idx1 = chunk(b"idx1", &idx);
        let mut avi = b"RIFF".to_vec();
        avi.extend_from_slice(&((4 + hdrl.len() + movi.len() + idx1.len()) as u32).to_le_bytes());
        avi.extend_from_slice(b"AVI ");
        avi.extend_from_slice(&hdrl);
        avi.extend_from_slice(&movi);
        avi.extend_from_slice(&idx1);
        avi
    }

    #[test]
    fn replays_cleanly_after_playback_ended() {
        let mut engine = VlcEngine::try_new().expect("libvlc should load");
        let wav_path = std::env::temp_dir().join("vlc_replay_ended.wav");
        let sample_rate: u32 = 8000;
        let num_samples: u32 = 1600; // 0.2s
        let data_bytes: u32 = num_samples * 2;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&sample_rate.to_le_bytes());
        wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        wav.resize(44 + data_bytes as usize, 0);
        std::fs::write(&wav_path, &wav).unwrap();

        engine.open_path(&wav_path).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
        while std::time::Instant::now() < deadline && engine.state() != PlaybackState::Ended {
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        assert_eq!(engine.state(), PlaybackState::Ended);

        assert!(engine.toggle_play_pause());
        let mut saw_active = false;
        for _ in 0..20 {
            let st = engine.state();
            if matches!(st, PlaybackState::Opening | PlaybackState::Buffering | PlaybackState::Playing) {
                saw_active = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        assert!(saw_active, "Expected playback to restart cleanly after Ended");
        engine.stop();
        let _ = std::fs::remove_file(&wav_path);
    }

    #[test]
    fn video_adjust_alters_rendered_pixels() {
        let mut engine = VlcEngine::try_new().expect("libvlc should load");
        engine.enable_vmem_fallback();
        let avi_path = std::env::temp_dir().join("vlc_adjust_px_test.avi");
        std::fs::write(&avi_path, build_solid_i420_avi(76, 84, 255, 10, 40)).unwrap();

        engine.open_path(&avi_path).unwrap();
        let mut seq = 0u64;
        let mut scratch = Vec::new();
        let mut before = None;
        for _ in 0..40 {
            if engine.frame_hub.take_image(&mut seq, &mut scratch).is_some() && scratch.len() >= 4 {
                before = Some((scratch[0], scratch[1], scratch[2]));
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let b4 = before.expect("Expected initial video frame");

        engine.set_video_adjust(true, 1.48, 1.61, 123, 2.32, 3.4);
        std::thread::sleep(std::time::Duration::from_millis(250));
        let mut after = None;
        for _ in 0..40 {
            if engine.frame_hub.take_image(&mut seq, &mut scratch).is_some() && scratch.len() >= 4 {
                let candidate = (scratch[0], scratch[1], scratch[2]);
                if candidate != b4 {
                    after = Some(candidate);
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let af = after.expect("Expected video adjust filter to modify rendered pixels");
        let delta = (b4.0 as i32 - af.0 as i32).abs()
            + (b4.1 as i32 - af.1 as i32).abs()
            + (b4.2 as i32 - af.2 as i32).abs();
        assert!(delta > 80, "Expected significant pixel delta, before={b4:?} after={af:?}");

        engine.set_video_adjust(false, 1.0, 1.0, 0, 1.0, 1.0);
        engine.stop();
        let _ = std::fs::remove_file(&avi_path);
    }

    #[test]
    fn respects_sub_autodetect_fuzzy_settings() {
        let dir = std::env::temp_dir().join("vlc_fuzzy_sub_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let avi_path = dir.join("movie.avi");
        let srt_path = dir.join("movie.srt");
        std::fs::write(&avi_path, build_solid_i420_avi(128, 128, 128, 10, 20)).unwrap();
        std::fs::write(&srt_path, "1\n00:00:00,000 --> 00:00:02,000\nAuto Line\n").unwrap();

        let mut engine_off = VlcEngine::try_new().unwrap();
        engine_off.enable_vmem_fallback();
        engine_off.sub_autodetect_fuzzy = 0;
        engine_off.embedded_sub_format = true;
        engine_off.open_path(&avi_path).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let (_, list_off) = engine_off.subtitle_tracks();
        engine_off.stop();

        let mut engine_on = VlcEngine::try_new().unwrap();
        engine_on.enable_vmem_fallback();
        engine_on.sub_autodetect_fuzzy = 4;
        engine_on.open_path(&avi_path).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(350));
        let (_, list_on) = engine_on.subtitle_tracks();
        engine_on.stop();

        assert!(list_on.len() >= 2, "Expected auto-detected sidecar subtitle when fuzzy=4, got {list_on:?}");
        assert!(list_off.len() <= list_on.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_hex_rgb_and_builds_subtitle_options() {
        assert_eq!(parse_hex_rgb("#FFFFFF"), 0x00FF_FFFF);
        assert_eq!(parse_hex_rgb("#f5e663"), 0x00F5_E663);
        assert_eq!(parse_hex_rgb("000000"), 0x0000_0000);
        assert_eq!(parse_hex_rgb("invalid"), 0x00FF_FFFF);
        assert_eq!(pct_to_u8(0), 0);
        assert_eq!(pct_to_u8(50), 128);
        assert_eq!(pct_to_u8(100), 255);

        let st = SubtitleStyle {
            font: "Segoe UI".to_string(),
            text_color: "#F5E663".to_string(),
            text_opacity: 90,
            bold: true,
            outline_color: "#000000".to_string(),
            outline_thickness: 0,
            bg_color: "#0000FF".to_string(),
            bg_opacity: 80,
            shadow_opacity: 20,
            text_scale: 125,
            margin: 30,
        };
        let opts = st.to_instance_options();
        assert!(opts.contains(&"--freetype-font=Segoe UI".to_string()));
        assert!(opts.contains(&format!("--freetype-color={}", 0x00F5_E663u32)));
        assert!(opts.contains(&"--freetype-opacity=230".to_string()));
        assert!(opts.contains(&"--freetype-bold".to_string()));
        assert!(opts.contains(&"--freetype-outline-thickness=0".to_string()));
        assert!(opts.contains(&"--freetype-outline-opacity=0".to_string()));
        assert!(opts.contains(&format!("--freetype-background-color={}", 0x0000_00FFu32)));
        assert!(opts.contains(&"--freetype-background-opacity=204".to_string()));
        assert!(opts.contains(&"--freetype-shadow-opacity=51".to_string()));
        assert!(opts.contains(&"--sub-text-scale=125".to_string()));
        assert!(opts.contains(&"--sub-margin=30".to_string()));
    }

    fn build_solid_i420_avi_sized(w: u32, h: u32, y: u8, u: u8, v: u8, fps: u32, nframes: u32) -> Vec<u8> {
        let y_len = (w * h) as usize;
        let uv_len = ((w / 2) * (h / 2)) as usize;
        let frame_size = (y_len + uv_len * 2) as u32;
        let mut frame = Vec::with_capacity(frame_size as usize);
        frame.resize(y_len, y);
        frame.resize(y_len + uv_len, u);
        frame.resize(y_len + uv_len * 2, v);

        let mut movi_payload = Vec::new();
        let mut idx = Vec::new();
        let mut off = 4u32;
        for _ in 0..nframes {
            movi_payload.extend_from_slice(b"00db");
            movi_payload.extend_from_slice(&frame_size.to_le_bytes());
            movi_payload.extend_from_slice(&frame);
            idx.extend_from_slice(b"00db");
            idx.extend_from_slice(&0x10u32.to_le_bytes());
            idx.extend_from_slice(&off.to_le_bytes());
            idx.extend_from_slice(&frame_size.to_le_bytes());
            off += 8 + frame_size;
        }
        let mut avih = Vec::new();
        for val in [1_000_000u32 / fps, w * fps * 3 / 2, 0, 0x10, nframes, 0, 1, frame_size, w, h, 0, 0, 0, 0] {
            avih.extend_from_slice(&val.to_le_bytes());
        }
        let mut strh = Vec::new();
        strh.extend_from_slice(b"vidsI420");
        strh.extend_from_slice(&0u32.to_le_bytes());
        strh.extend_from_slice(&0u16.to_le_bytes());
        strh.extend_from_slice(&0u16.to_le_bytes());
        for val in [0u32, 1, fps, 0, nframes, frame_size, 0, 0] {
            strh.extend_from_slice(&val.to_le_bytes());
        }
        for val in [0i16, 0, w as i16, h as i16] {
            strh.extend_from_slice(&val.to_le_bytes());
        }
        let mut strf = Vec::new();
        for val in [40u32, w, h] { strf.extend_from_slice(&val.to_le_bytes()); }
        strf.extend_from_slice(&1u16.to_le_bytes());
        strf.extend_from_slice(&12u16.to_le_bytes());
        strf.extend_from_slice(b"I420");
        for val in [frame_size, 0, 0, 0, 0] { strf.extend_from_slice(&val.to_le_bytes()); }
        let chunk = |cid: &[u8; 4], data: &[u8]| -> Vec<u8> {
            let mut out = cid.to_vec();
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(data);
            out
        };
        let list = |lt: &[u8; 4], data: &[u8]| -> Vec<u8> {
            let mut out = b"LIST".to_vec();
            out.extend_from_slice(&((4 + data.len()) as u32).to_le_bytes());
            out.extend_from_slice(lt);
            out.extend_from_slice(data);
            out
        };
        let mut strl_in = chunk(b"strh", &strh);
        strl_in.extend_from_slice(&chunk(b"strf", &strf));
        let mut hdrl_in = chunk(b"avih", &avih);
        hdrl_in.extend_from_slice(&list(b"strl", &strl_in));
        let hdrl = list(b"hdrl", &hdrl_in);
        let movi = list(b"movi", &movi_payload);
        let idx1 = chunk(b"idx1", &idx);
        let mut avi = b"RIFF".to_vec();
        avi.extend_from_slice(&((4 + hdrl.len() + movi.len() + idx1.len()) as u32).to_le_bytes());
        avi.extend_from_slice(b"AVI ");
        avi.extend_from_slice(&hdrl);
        avi.extend_from_slice(&movi);
        avi.extend_from_slice(&idx1);
        avi
    }

    #[test]
    fn subtitle_style_alters_rendered_pixels() {
        let dir = std::env::temp_dir().join("vlc_sub_style_px_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let avi_path = dir.join("clip.avi");
        let srt_path = dir.join("clip.srt");
        std::fs::write(&avi_path, build_solid_i420_avi_sized(320, 180, 16, 128, 128, 10, 30)).unwrap();
        std::fs::write(&srt_path, "1\n00:00:00,000 --> 00:00:03,000\nSUBTITLE TEST LINE\n").unwrap();

        let mut engine = VlcEngine::try_new().unwrap();
        engine.enable_vmem_fallback();
        engine.sub_autodetect_fuzzy = 4;

        let measure_blue = |eng: &mut VlcEngine| -> usize {
            eng.open_path(&avi_path).unwrap();
            let mut seq = 0u64;
            let mut scratch = Vec::new();
            let mut max_blue = 0usize;
            let mut frames = 0usize;
            for _ in 0..40 {
                if eng.frame_hub.take_image(&mut seq, &mut scratch).is_some() {
                    frames += 1;
                    let blue = scratch
                        .chunks_exact(4)
                        .filter(|px| px[2] > 160 && px[0] < 80 && px[1] < 80)
                        .count();
                    max_blue = max_blue.max(blue);
                    if frames >= 12 {
                        break;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            eng.stop();
            max_blue
        };

        let blue_def = measure_blue(&mut engine);
        engine
            .rebuild_instance_for_subtitle_style(SubtitleStyle {
                bg_color: "#0000FF".to_string(),
                bg_opacity: 100,
                text_color: "#F5E663".to_string(),
                text_scale: 130,
                margin: 20,
                ..SubtitleStyle::default()
            })
            .expect("rebuild_instance_for_subtitle_style should succeed");
        let blue_box = measure_blue(&mut engine);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            blue_box > blue_def + 500,
            "Expected blue subtitle background box pixels after instance rebuild, def={blue_def} boxed={blue_box}"
        );
    }
}
