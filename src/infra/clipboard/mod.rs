pub(crate) mod deflate;
mod image_codec;
mod media_cache;
mod platform;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use arboard::Clipboard;

pub use deflate::adler32;
pub use image_codec::{
    crc32_ieee, crc32_update, decode_base64, decode_bmp_to_rgba, encode_rgba_png,
};
pub use media_cache::{
    enforce_media_cache_quota, sha256, sha256_hex, MEDIA_CACHE_MAX_BYTES, MEDIA_CACHE_MAX_FILES,
};
pub use platform::windows_path_to_wsl;

static TMP_MEDIA_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedMediaImage {
    pub path: PathBuf,
    pub mime_type: &'static str,
}

fn default_media_cache_dir() -> Option<PathBuf> {
    crate::infra::paths::frontal_dir().map(|dir| dir.join("cache").join("media"))
}

struct ClipboardState {
    last_seq: u64,
    board: Option<Clipboard>,
    isolated_buffer: Option<String>,
}

pub struct SystemClipboard {
    internal: Arc<Mutex<ClipboardState>>,
    next_seq: AtomicU64,
    last_applied_seq: Arc<AtomicU64>,
    emit_osc52: bool,
    isolated_image: Option<(u32, u32, Vec<u8>)>,
    media_cache_dir: Option<PathBuf>,
}

fn try_write_clipboard(
    internal: &Mutex<ClipboardState>,
    last_applied_seq: &AtomicU64,
    seq: u64,
    text: &str,
    is_isolated: bool,
) -> bool {
    let mut guard = internal.lock().unwrap_or_else(|e| e.into_inner());
    if seq <= guard.last_seq {
        return true;
    }
    guard.last_seq = seq;
    last_applied_seq.fetch_max(seq, Ordering::AcqRel);
    if is_isolated {
        guard.isolated_buffer = Some(text.to_string());
        return true;
    }
    if let Some(ref mut cb) = guard.board {
        cb.set_text(text).is_ok()
    } else {
        false
    }
}

impl SystemClipboard {
    pub fn new() -> Self {
        Self {
            internal: Arc::new(Mutex::new(ClipboardState {
                last_seq: 0,
                board: Clipboard::new().ok(),
                isolated_buffer: None,
            })),
            next_seq: AtomicU64::new(1),
            last_applied_seq: Arc::new(AtomicU64::new(0)),
            emit_osc52: true,
            isolated_image: None,
            media_cache_dir: default_media_cache_dir(),
        }
    }

    pub fn new_isolated() -> Self {
        Self {
            internal: Arc::new(Mutex::new(ClipboardState {
                last_seq: 0,
                board: None,
                isolated_buffer: None,
            })),
            next_seq: AtomicU64::new(1),
            last_applied_seq: Arc::new(AtomicU64::new(0)),
            emit_osc52: false,
            isolated_image: None,
            media_cache_dir: None,
        }
    }

    pub fn new_isolated_with_dir(dir: PathBuf) -> Self {
        Self {
            internal: Arc::new(Mutex::new(ClipboardState {
                last_seq: 0,
                board: None,
                isolated_buffer: None,
            })),
            next_seq: AtomicU64::new(1),
            last_applied_seq: Arc::new(AtomicU64::new(0)),
            emit_osc52: false,
            isolated_image: None,
            media_cache_dir: Some(dir),
        }
    }

    pub fn set_media_cache_dir(&mut self, dir: PathBuf) {
        self.media_cache_dir = Some(dir);
    }

    pub fn set_isolated_image(&mut self, width: u32, height: u32, rgba: Vec<u8>) {
        self.isolated_image = Some((width, height, rgba));
    }

    pub fn clear_isolated_image(&mut self) {
        self.isolated_image = None;
    }

    pub fn is_isolated(&self) -> bool {
        !self.emit_osc52
    }

    pub fn resolve_media_cache_dir(&self) -> Option<PathBuf> {
        self.media_cache_dir.clone().or_else(|| {
            if self.is_isolated() {
                Some(std::env::temp_dir().join("frontal_isolated_media"))
            } else {
                default_media_cache_dir()
            }
        })
    }

    pub fn get_image(&mut self) -> Result<Option<SavedMediaImage>, String> {
        let cache_dir = self
            .resolve_media_cache_dir()
            .ok_or_else(|| "unable to resolve media cache directory".to_string())?;
        if self.is_isolated() {
            let Some((w, h, bytes)) = self.isolated_image.clone() else {
                return Ok(None);
            };
            return save_rgba_png_dedup(&cache_dir, w, h, &bytes).map(Some);
        }
        let image_res = {
            let mut guard = self.internal.lock().unwrap_or_else(|e| e.into_inner());
            guard.board.as_mut().and_then(|cb| cb.get_image().ok())
        };
        if let Some(img) = image_res {
            let w = u32::try_from(img.width)
                .map_err(|_| "clipboard image width overflow".to_string())?;
            let h = u32::try_from(img.height)
                .map_err(|_| "clipboard image height overflow".to_string())?;
            return save_rgba_png_dedup(&cache_dir, w, h, img.bytes.as_ref()).map(Some);
        }
        platform::read_system_clipboard_image(&cache_dir)
    }

    pub fn get_text(&mut self) -> Option<String> {
        if self.is_isolated() {
            return self
                .internal
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .isolated_buffer
                .clone();
        }
        let text_opt = {
            let mut guard = self.internal.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .board
                .as_mut()
                .and_then(|cb| cb.get_text().ok())
                .filter(|s| !s.is_empty())
        };
        text_opt.or_else(platform::read_system_clipboard_text)
    }

    pub fn set_text(&mut self, text: &str) -> Result<(), String> {
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        let is_isolated = self.is_isolated();
        if !try_write_clipboard(
            &self.internal,
            &self.last_applied_seq,
            seq,
            text,
            is_isolated,
        ) && self.emit_osc52
        {
            Self::write_osc52_stdout(text);
        }
        Ok(())
    }

    pub fn prepare_background_write(
        &self,
    ) -> (u64, impl FnOnce(String) -> Option<String> + Send + 'static) {
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        let internal = Arc::clone(&self.internal);
        let last_applied_seq = Arc::clone(&self.last_applied_seq);
        let emit_osc52 = self.emit_osc52;
        let is_isolated = self.is_isolated();
        let write_fn = move |text: String| {
            let ok = try_write_clipboard(&internal, &last_applied_seq, seq, &text, is_isolated);
            if !ok && emit_osc52 {
                Some(text)
            } else {
                None
            }
        };
        (seq, write_fn)
    }

    pub fn last_applied_seq(&self) -> u64 {
        self.last_applied_seq.load(Ordering::Acquire)
    }

    pub fn write_osc52_stdout(text: &str) {
        let osc = Self::format_osc52(text);
        let stdout = std::io::stdout();
        let mut handle = stdout.lock();
        let _ = std::io::Write::write_all(&mut handle, osc.as_bytes());
        let _ = std::io::Write::flush(&mut handle);
    }

    pub fn format_osc52(text: &str) -> String {
        format!("\x1b]52;c;{}\x07", Self::encode_base64(text.as_bytes()))
    }

    pub fn encode_base64(data: &[u8]) -> String {
        crate::protocol::acp::encode_base64(data)
    }
}

impl Default for SystemClipboard {
    fn default() -> Self {
        Self::new()
    }
}

fn write_atomic_dedup<F>(
    cache_dir: &Path,
    file_name: String,
    mime_type: &'static str,
    build_bytes: F,
) -> Result<SavedMediaImage, String>
where
    F: FnOnce() -> Result<Vec<u8>, String>,
{
    let file_path = cache_dir.join(file_name);
    if file_path.is_file() {
        if let Ok(file) = fs::OpenOptions::new().write(true).open(&file_path) {
            let _ = file.set_modified(SystemTime::now());
        }
        return Ok(SavedMediaImage {
            path: file_path,
            mime_type,
        });
    }
    let bytes = build_bytes()?;
    fs::create_dir_all(cache_dir)
        .map_err(|e| format!("failed to create media cache dir: {}", e))?;
    let seq = TMP_MEDIA_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = cache_dir.join(format!(".tmp_{}_{}.part", std::process::id(), seq));
    if let Err(err) = fs::write(&tmp_path, &bytes) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("failed to write cached image: {}", err));
    }
    if let Err(err) = fs::rename(&tmp_path, &file_path) {
        let _ = fs::remove_file(&tmp_path);
        if file_path.is_file() {
            return Ok(SavedMediaImage {
                path: file_path,
                mime_type,
            });
        }
        return Err(format!("failed to finalize cached image: {}", err));
    }
    enforce_media_cache_quota(
        cache_dir,
        MEDIA_CACHE_MAX_BYTES,
        MEDIA_CACHE_MAX_FILES,
        Some(&file_path),
    );
    Ok(SavedMediaImage {
        path: file_path,
        mime_type,
    })
}

pub fn save_rgba_png_dedup(
    cache_dir: &Path,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<SavedMediaImage, String> {
    let hash = sha256_hex(rgba);
    let file_name = format!("img_{}x{}_{}.png", width, height, hash);
    write_atomic_dedup(cache_dir, file_name, "image/png", || {
        encode_rgba_png(width, height, rgba)
    })
}

pub fn save_encoded_media_dedup(
    cache_dir: &Path,
    bytes: &[u8],
    extension: &str,
    mime_type: &'static str,
) -> Result<SavedMediaImage, String> {
    if bytes.is_empty() {
        return Err("image payload is empty".to_string());
    }
    let hash = sha256_hex(bytes);
    let file_name = format!("img_{}_{}.{}", hash, bytes.len(), extension);
    write_atomic_dedup(cache_dir, file_name, mime_type, || Ok(bytes.to_vec()))
}

pub fn read_system_clipboard_media_or_text(
    cache_dir: Option<PathBuf>,
) -> Result<(Option<SavedMediaImage>, Option<String>), String> {
    let dir = cache_dir
        .or_else(default_media_cache_dir)
        .ok_or_else(|| "unable to resolve media cache directory".to_string())?;
    if let Some(saved) = platform::read_system_clipboard_image(&dir)? {
        return Ok((Some(saved), None));
    }
    Ok((None, platform::read_system_clipboard_text()))
}
