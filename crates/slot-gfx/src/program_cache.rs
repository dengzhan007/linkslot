//! Shader program binary cache.
//!
//! The Mali driver compiles a program when it is linked; the boot compositor
//! links seven or eight of them, which is most of the ~360 ms compositor stage
//! on the H700.  `GL_OES_get_program_binary` lets a later boot load the binary
//! the driver itself produced instead of compiling it again.
//!
//! Everything here is best-effort: a missing extension, an unreadable or
//! stale file, or a failed link all fall back to compiling, and the cache is
//! only enabled when the frontend points it at a card directory.

use std::ffi::{c_char, c_void, CStr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use crate::surface::Surface;

type GetProgramBinaryOes = unsafe extern "C" fn(
    gl::types::GLuint,
    gl::types::GLsizei,
    *mut gl::types::GLsizei,
    *mut gl::types::GLenum,
    *mut c_void,
);
type ProgramBinaryOes = unsafe extern "C" fn(
    gl::types::GLuint,
    gl::types::GLenum,
    *const c_void,
    gl::types::GLsizei,
);

const PROGRAM_BINARY_LENGTH_OES: gl::types::GLenum = 0x8741;

struct Binary {
    get: Option<GetProgramBinaryOes>,
    put: Option<ProgramBinaryOes>,
    driver: String,
}

static BINARY: OnceLock<Binary> = OnceLock::new();
static CACHE_DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
static LOGGED: AtomicBool = AtomicBool::new(false);

/// Point the cache at a writable card directory.  Host builds never call this,
/// so they keep compiling every program as before.
pub fn set_program_cache(dir: PathBuf) {
    eprintln!("slot: gl cache: dir {}", dir.display());
    let _ = CACHE_DIR.set(Some(dir));
}

/// Resolve the extension entry points and the driver identity once a context
/// is current.  Called from [`crate::gl::load`].
pub(crate) fn resolve(surface: &dyn Surface) {
    let _ = BINARY.set(Binary {
        get: function(surface, "glGetProgramBinaryOES"),
        put: function(surface, "glProgramBinaryOES"),
        driver: driver_string(),
    });
}

fn function<T: Copy>(surface: &dyn Surface, name: &str) -> Option<T> {
    let pointer = surface.proc_address(name);
    if pointer.is_null() {
        return None;
    }
    // Extension entry points have the C ABI the typedefs above declare.
    Some(unsafe { std::mem::transmute_copy(&pointer) })
}

fn driver_string() -> String {
    let mut out = String::new();
    for (label, name) in [
        ("vendor", gl::VENDOR),
        ("renderer", gl::RENDERER),
        ("version", gl::VERSION),
    ] {
        let pointer = unsafe { gl::GetString(name) };
        if pointer.is_null() {
            continue;
        }
        let text = unsafe { CStr::from_ptr(pointer as *const c_char) }.to_string_lossy();
        out.push_str(label);
        out.push('=');
        out.push_str(&text);
        out.push('\n');
    }
    out
}

fn cache_dir() -> Option<&'static Path> {
    CACHE_DIR.get()?.as_deref()
}

/// FNV-1a over a format tag, the driver strings and both shader sources, so a
/// firmware/driver change or a source edit retires the old binary.
fn key(driver: &str, vert: &str, frag: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for part in ["slot-gl-v1", driver, vert, frag] {
        for byte in part.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100_0000_01b3);
        }
    }
    hash
}

fn path_for(dir: &Path, key: u64) -> PathBuf {
    dir.join(format!("{key:016x}.bin"))
}

/// Build a program from a cached binary, or `None` to compile it.
pub(crate) fn load(vert: &str, frag: &str) -> Option<gl::types::GLuint> {
    let dir = cache_dir()?;
    let binary = BINARY.get()?;
    let (get, put) = (binary.get?, binary.put?);
    let _ = get;
    if !extension_available() {
        return None;
    }
    let key = key(&binary.driver, vert, frag);
    let bytes = match std::fs::read(path_for(dir, key)) {
        Ok(bytes) => bytes,
        Err(_) => {
            eprintln!("slot: gl cache: miss {key:016x}");
            return None;
        }
    };
    let (format, data) = bytes.split_first_chunk::<4>()?;
    let format = u32::from_le_bytes(*format);
    unsafe {
        let program = gl::CreateProgram();
        put(
            program,
            format,
            data.as_ptr() as *const c_void,
            data.len() as gl::types::GLsizei,
        );
        let mut ok = 0;
        gl::GetProgramiv(program, gl::LINK_STATUS, &mut ok);
        if ok == 0 {
            gl::DeleteProgram(program);
            eprintln!("slot: gl cache: reject {key:016x}");
            return None;
        }
        eprintln!("slot: gl cache: hit {key:016x}");
        Some(program)
    }
}

/// Store a freshly linked program for the next boot.
pub(crate) fn save(program: gl::types::GLuint, vert: &str, frag: &str) {
    let Some(dir) = cache_dir() else { return };
    let Some(binary) = BINARY.get() else { return };
    let (Some(get), Some(_)) = (binary.get, binary.put) else {
        return;
    };
    if !extension_available() {
        return;
    }
    let key = key(&binary.driver, vert, frag);
    unsafe {
        let mut len = 0;
        gl::GetProgramiv(program, PROGRAM_BINARY_LENGTH_OES, &mut len);
        if len <= 0 {
            eprintln!("slot: gl cache: no binary {key:016x}");
            return;
        }
        let mut data = vec![0u8; len as usize];
        let mut written = 0;
        let mut format = 0;
        get(
            program,
            len,
            &mut written,
            &mut format,
            data.as_mut_ptr() as *mut c_void,
        );
        if written <= 0 || written > len {
            eprintln!("slot: gl cache: short binary {key:016x} ({written} of {len})");
            return;
        }
        data.truncate(written as usize);
        let mut out = Vec::with_capacity(4 + data.len());
        out.extend_from_slice(&format.to_le_bytes());
        out.extend_from_slice(&data);
        let _ = std::fs::create_dir_all(dir);
        let tmp = dir.join(format!("{key:016x}.tmp"));
        if std::fs::write(&tmp, &out).is_ok() {
            match std::fs::rename(&tmp, path_for(dir, key)) {
                Ok(()) => eprintln!("slot: gl cache: save {key:016x}"),
                Err(error) => eprintln!("slot: gl cache: save {key:016x}: {error}"),
            }
        }
    }
}

/// Log once whether the driver exposes the extension.
fn extension_available() -> bool {
    let available = BINARY
        .get()
        .is_some_and(|binary| binary.get.is_some() && binary.put.is_some());
    if !LOGGED.swap(true, Ordering::Relaxed) {
        eprintln!(
            "slot: gl cache: OES get_program_binary {}",
            if available { "available" } else { "absent" }
        );
    }
    available
}

#[cfg(test)]
mod tests {
    use super::key;

    #[test]
    fn the_key_follows_the_driver_and_the_sources() {
        assert_eq!(key("d", "v", "f"), key("d", "v", "f"));
        assert_ne!(key("d", "v", "f"), key("d", "v2", "f"));
        assert_ne!(key("d", "v", "f"), key("d", "f", "v"));
        assert_ne!(key("d", "v", "f"), key("d2", "v", "f"));
    }
}
