use std::ffi::c_void;
use std::fmt::Write;

const SIGNALS: [(i32, &str); 5] = [
    (libc::SIGSEGV, "SIGSEGV"),
    (libc::SIGBUS, "SIGBUS"),
    (libc::SIGILL, "SIGILL"),
    (libc::SIGFPE, "SIGFPE"),
    (libc::SIGABRT, "SIGABRT"),
];

/// A dedicated signal stack: without it `SA_ONSTACK` does nothing, and a
/// crash caused by stack exhaustion faults again *inside* the handler — with
/// `SA_RESETHAND` already having restored the default disposition, the
/// process then dies before a single log line is written.
const ALT_STACK_BYTES: usize = 128 * 1024;

/// glibc only names the anonymous-mmap flag `MAP_ANONYMOUS`, the macOS
/// bindings only carry `MAP_ANON`; bind one constant per OS so the device
/// (linux) and the desktop check (macOS) both compile.
#[cfg(target_os = "macos")]
const MAP_ANON_LOCAL: libc::c_int = libc::MAP_ANON;
#[cfg(not(target_os = "macos"))]
const MAP_ANON_LOCAL: libc::c_int = libc::MAP_ANONYMOUS;

pub fn install() {
    unsafe {
        let mem = libc::mmap(
            std::ptr::null_mut(),
            ALT_STACK_BYTES,
            libc::PROT_READ | libc::PROT_WRITE,
            // `MAP_ANON_LOCAL` is the anonymous flag that exists on both
            // glibc and the macOS bindings (they disagree on the name).
            libc::MAP_PRIVATE | MAP_ANON_LOCAL,
            -1,
            0,
        );
        if mem != libc::MAP_FAILED {
            let mut alt: libc::stack_t = std::mem::zeroed();
            // `ss_sp` is `*mut c_void` on Linux, `*mut c_char` on macOS.
            alt.ss_sp = mem as _;
            alt.ss_size = ALT_STACK_BYTES;
            alt.ss_flags = 0;
            libc::sigaltstack(&alt, std::ptr::null_mut());
        }
    }
    for (sig, _) in SIGNALS {
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_crash as *const () as usize;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_RESETHAND;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(sig, &action, std::ptr::null_mut());
        }
    }
}

struct Line {
    buf: [u8; 1024],
    len: usize,
}

impl Write for Line {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let n = s.len().min(self.buf.len() - self.len);
        self.buf[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
        self.len += n;
        Ok(())
    }
}

/// Async-signal-safe on purpose. The previous version called `dladdr` (which
/// takes the dynamic-loader lock) and formatted thread/library names through
/// `CStr::to_string_lossy` (which allocates when the bytes are not UTF-8).
/// This app dlopens libretro cores constantly, so a crash *inside* the
/// loader or the allocator would have deadlocked its own crash report.
/// Everything below only reads the ucontext, formats into a fixed buffer and
/// writes to a descriptor: symbolise offline with `addr2line` against the
/// logged addresses.
extern "C" fn on_crash(sig: i32, info: *mut libc::siginfo_t, ctx: *mut c_void) {
    let mut line = Line {
        buf: [0; 1024],
        len: 0,
    };
    let name = SIGNALS
        .iter()
        .find(|(s, _)| *s == sig)
        .map_or("signal", |(_, n)| n);
    let addr = unsafe { fault_address(info) };
    let (pc, lr) = unsafe { registers(ctx) };
    // `pthread_self` is a plain value read (safe in a handler) and identifies
    // the crashed thread well enough to line up with the per-thread logs.
    let tid = unsafe { libc::pthread_self() } as usize;
    let _ = write!(
        line,
        "slot: crash: {name} in thread {tid:#x} addr {addr:#x} pc {pc:#x}"
    );
    if let Some(lr) = lr {
        let _ = write!(line, " lr {lr:#x}");
    }
    let _ = write!(
        line,
        " (symbolise offline: addr2line -fCe <exe-or-core> {pc:#x})"
    );
    let _ = writeln!(line);
    unsafe {
        libc::write(2, line.buf.as_ptr() as *const c_void, line.len);
        libc::raise(sig);
    }
}

#[cfg(target_os = "linux")]
unsafe fn fault_address(info: *mut libc::siginfo_t) -> usize {
    (*info).si_addr() as usize
}

#[cfg(target_os = "macos")]
unsafe fn fault_address(info: *mut libc::siginfo_t) -> usize {
    (*info).si_addr as usize
}

#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
unsafe fn registers(ctx: *mut c_void) -> (usize, Option<usize>) {
    let mc = &(*(ctx as *mut libc::ucontext_t)).uc_mcontext;
    (mc.pc as usize, Some(mc.regs[30] as usize))
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
unsafe fn registers(ctx: *mut c_void) -> (usize, Option<usize>) {
    let mc = &(*(ctx as *mut libc::ucontext_t)).uc_mcontext;
    (mc.gregs[libc::REG_RIP as usize] as usize, None)
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
unsafe fn registers(ctx: *mut c_void) -> (usize, Option<usize>) {
    let ss = &(*(*(ctx as *mut libc::ucontext_t)).uc_mcontext).__ss;
    (ss.__pc as usize, Some(ss.__lr as usize))
}

#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
unsafe fn registers(ctx: *mut c_void) -> (usize, Option<usize>) {
    let ss = &(*(*(ctx as *mut libc::ucontext_t)).uc_mcontext).__ss;
    (ss.__rip as usize, None)
}
