//! The game as an Android app. The agent is loaded into its process through JVMTI
//! (`cmd activity attach-agent`). Touches go straight into the cocos2d GL view as MotionEvents, at
//! the points that the snapshot reports, converted to pixels of the surface. This avoids guessing
//! display rotation, window position, or how a stale GL frame sits on the display.

use crate::touch::{Act, Deliver};
use jni_sys::{jclass, jmethodID, jobject, jvalue, JNIEnv, JavaVM, JNI_OK};
use std::ffi::CString;
use std::process::Command;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

static VM: AtomicPtr<JavaVM> = AtomicPtr::new(std::ptr::null_mut());
pub const THREAD: &str = "ffbe-agent";

/// The pages that the PC version shows over the game (see `pc.rs`) are windows of Android here, which this does not see.
pub fn page_state() -> u32 {
    0
}
pub fn ask_page(_: &str) -> Result<([f32; 4], String), String> {
    Err("no page".into())
}
pub fn show_window() {}

macro_rules! jni {
    ($env:expr, $f:ident $(, $a:expr)*) => {
        unsafe { (**$env).$f.expect(stringify!($f))($env $(, $a)*) }
    };
}

fn cs(s: &str) -> CString {
    CString::new(s).unwrap_or_default()
}

/// The agent thread is attached to the VM only while it runs Java code: an attached
/// thread busy reading memory would hold up the garbage collector's thread suspension.
struct Attached(*mut JNIEnv);

impl Attached {
    fn new() -> Result<Attached, String> {
        let vm = VM.load(Ordering::Relaxed);
        if vm.is_null() {
            return Err("no VM".into());
        }
        let mut env: *mut JNIEnv = std::ptr::null_mut();
        let attach = unsafe { (**vm).AttachCurrentThreadAsDaemon.expect("attach")(vm, (&mut env as *mut *mut JNIEnv).cast(), std::ptr::null_mut()) };
        if attach != JNI_OK || env.is_null() {
            return Err("attach failed".into());
        }
        Ok(Attached(env))
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        let vm = VM.load(Ordering::Relaxed);
        unsafe { (**vm).DetachCurrentThread.expect("detach")(vm) };
    }
}

/// JNI classes (global refs) and methods, resolved once. The view is looked up on every
/// gesture, so a recreated activity is picked up.
pub struct Finger { env: *mut JNIEnv, glv: jclass, instance: jmethodID, on_touch: jmethodID, event: jclass, obtain: jmethodID, recycle: jmethodID, clock: jclass, uptime: jmethodID }

impl Finger {
    /// Resolve the classes and methods used (attached for the duration only).
    pub fn new() -> Result<Finger, String> {
        let a = Attached::new()?;
        let env = a.0;
        // Every local reference made here dies with this frame; only globals survive.
        if jni!(env, PushLocalFrame, 32) != 0 {
            return Err("no local frame".into());
        }
        let r = Resolver { env }.resolve();
        jni!(env, PopLocalFrame, std::ptr::null_mut());
        r
    }

    /// Run `f` attached to the VM. It gets the way to deliver one MotionEvent to the game's view.
    pub fn touch(&self, f: impl FnOnce(&mut Deliver) -> Result<(), String>) -> Result<(), String> {
        let a = Attached::new()?;
        // `env` is valid for this attachment only; the globals belong to `self`, so this copy must not drop them.
        let s = std::mem::ManuallyDrop::new(Finger { env: a.0, ..*self });
        // A local reference that dies with the attachment.
        let view = jni!(s.env, CallStaticObjectMethodA, s.glv, s.instance, std::ptr::null());
        let view = Resolver { env: s.env }.nonnull(view, "no game view")?;
        let mut down = 0;
        f(&mut |act, at| {
            if act == Act::Down {
                down = s.now();
            }
            s.send(view, down, act, at)
        })
    }

    fn now(&self) -> i64 {
        jni!(self.env, CallStaticLongMethodA, self.clock, self.uptime, std::ptr::null())
    }

    fn send(&self, view: jobject, down: i64, act: Act, (x, y): (f32, f32)) -> Result<(), String> {
        let (j, zoom) = (Resolver { env: self.env }, crate::zoom());
        let action = match act {
            Act::Down => 0,
            Act::Up => 1,
            Act::Move => 2,
        };
        let args = [jvalue { j: down }, jvalue { j: self.now() }, jvalue { i: action }, jvalue { f: x / zoom }, jvalue { f: y / zoom }, jvalue { i: 0 }];
        let ev = j.nonnull(jni!(self.env, CallStaticObjectMethodA, self.event, self.obtain, args.as_ptr()), "obtain")?;
        jni!(self.env, CallBooleanMethodA, view, self.on_touch, [jvalue { l: ev }].as_ptr());
        let r = j.check();
        jni!(self.env, CallVoidMethodA, ev, self.recycle, std::ptr::null());
        jni!(self.env, DeleteLocalRef, ev);
        r.and(j.check())
    }
}

impl Drop for Finger {
    /// Release the globals.
    fn drop(&mut self) {
        if let Ok(a) = Attached::new() {
            for g in [self.glv, self.event, self.clock] {
                jni!(a.0, DeleteGlobalRef, g);
            }
        }
    }
}

/// JNI lookups with Java exceptions turned into errors (and cleared).
struct Resolver { env: *mut JNIEnv }

impl Resolver {
    fn resolve(&self) -> Result<Finger, String> {
        let env = self.env;
        let thread = self.class("android/app/ActivityThread")?;
        let app = self.call_static_obj(thread, "currentApplication", "()Landroid/app/Application;", &[])?;
        let loader = self.call_obj(app, "android/content/Context", "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?;
        let name = jni!(env, NewStringUTF, cs("org.cocos2dx.lib.Cocos2dxGLSurfaceView").as_ptr());
        let glv = self.call_obj(loader, "java/lang/ClassLoader", "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[jvalue { l: name }])?;
        let instance = self.static_method(glv, "getInstance", "()Lorg/cocos2dx/lib/Cocos2dxGLSurfaceView;")?;
        let event = self.class("android/view/MotionEvent")?;
        let clock = self.class("android/os/SystemClock")?;
        let view = self.class("android/view/View")?;
        Ok(Finger {
            env,
            on_touch: self.method(view, "onTouchEvent", "(Landroid/view/MotionEvent;)Z")?,
            obtain: self.static_method(event, "obtain", "(JJIFFI)Landroid/view/MotionEvent;")?,
            recycle: self.method(event, "recycle", "()V")?,
            uptime: self.static_method(clock, "uptimeMillis", "()J")?,
            glv: jni!(env, NewGlobalRef, glv),
            instance,
            event: jni!(env, NewGlobalRef, event),
            clock: jni!(env, NewGlobalRef, clock),
        })
    }
    fn check(&self) -> Result<(), String> {
        if jni!(self.env, ExceptionCheck) != 0 {
            jni!(self.env, ExceptionClear);
            return Err("java exception".into());
        }
        Ok(())
    }
    fn nonnull<T>(&self, p: *mut T, what: &str) -> Result<*mut T, String> {
        self.check().map_err(|e| format!("{what}: {e}"))?;
        if p.is_null() { Err(format!("{what}: null")) } else { Ok(p) }
    }
    fn class(&self, name: &str) -> Result<jclass, String> {
        self.nonnull(jni!(self.env, FindClass, cs(name).as_ptr()), name)
    }
    fn method(&self, c: jclass, name: &str, sig: &str) -> Result<jmethodID, String> {
        let m = jni!(self.env, GetMethodID, c, cs(name).as_ptr(), cs(sig).as_ptr());
        self.nonnull(m as *mut u8, name).map(|p| p as jmethodID)
    }
    fn static_method(&self, c: jclass, name: &str, sig: &str) -> Result<jmethodID, String> {
        let m = jni!(self.env, GetStaticMethodID, c, cs(name).as_ptr(), cs(sig).as_ptr());
        self.nonnull(m as *mut u8, name).map(|p| p as jmethodID)
    }
    fn call_static_obj(&self, c: jclass, name: &str, sig: &str, args: &[jvalue]) -> Result<jobject, String> {
        let m = self.static_method(c, name, sig)?;
        self.nonnull(jni!(self.env, CallStaticObjectMethodA, c, m, args.as_ptr()), name)
    }
    fn call_obj(&self, obj: jobject, class: &str, name: &str, sig: &str, args: &[jvalue]) -> Result<jobject, String> {
        let m = self.method(self.class(class)?, name, sig)?;
        self.nonnull(jni!(self.env, CallObjectMethodA, obj, m, args.as_ptr()), name)
    }
}

/// Address ranges this agent never reads: the ART runtime's heaps. Its concurrent
/// compacting GC protects them with userfaultfd, and touching a page mid-compaction can
/// stall threads until ART aborts the process. Scene data lives in the native heap.
fn forbidden(a: u64) -> bool {
    // Heaps grow: refresh the list every couple of seconds.
    type Ranges = Option<(Instant, Vec<(u64, u64)>)>;
    static RANGES: std::sync::Mutex<Ranges> = std::sync::Mutex::new(None);
    let mut g = RANGES.lock().unwrap_or_else(|e| e.into_inner());
    if g.as_ref().is_none_or(|(t, _)| t.elapsed() > Duration::from_secs(2)) {
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
        let mut v: Vec<(u64, u64)> = maps
            .lines()
            .filter(|l| l.contains("dalvik") || l.contains("[anon:art"))
            .filter_map(|l| {
                let (lo, hi) = l.split_whitespace().next()?.split_once('-')?;
                Some((u64::from_str_radix(lo, 16).ok()?, u64::from_str_radix(hi, 16).ok()?))
            })
            .collect();
        v.sort_unstable();
        *g = Some((Instant::now(), v));
    }
    let r = &g.as_ref().expect("ranges").1;
    let i = r.partition_point(|x| x.0 <= a);
    i > 0 && a < r[i - 1].1
}

/// Copy `n` bytes of the game's memory; false when it cannot be read.
pub fn read(a: u64, to: *mut u8, n: usize) -> bool {
    if forbidden(a) {
        return false;
    }
    let l = libc::iovec { iov_base: to.cast(), iov_len: n };
    let r = libc::iovec { iov_base: a as *mut _, iov_len: n };
    static PID: OnceLock<libc::pid_t> = OnceLock::new();
    let pid = *PID.get_or_init(|| unsafe { libc::getpid() });
    unsafe { libc::process_vm_readv(pid, &l, 1, &r, 1, 0) == n as isize }
}

/// Load address of libgame.so.
pub fn library() -> Option<u64> {
    let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
    maps.lines().find(|l| l.contains("libgame.so")).and_then(|l| u64::from_str_radix(l.split('-').next()?, 16).ok())
}

/// Duels are only in FFBE ReVision.
pub fn library_with(_: u64, _: &[u8]) -> Option<u64> {
    None
}

/// The clock that the game notes its frames with, in nanoseconds.
pub fn now() -> u64 {
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    now.tv_sec as u64 * 1_000_000_000 + now.tv_nsec as u64
}

/// The arena is only in FFBE ReVision.
pub fn ranking_state() -> u32 {
    0
}

pub fn ask_ranking() -> Result<(), String> {
    Err("only the PC version can".into())
}

/// FFBE ReVision is played in its Windows version only.
pub fn online() -> bool {
    false
}

pub fn refresh() {}

/// Make this thread run before the others of the game, or after them.
pub fn priority(high: bool) {
    if !high {
        unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
    }
}

/// The agent takes no more requests.
pub fn ended() {}

/// Where the game keeps the files of Exvius Offline.
pub fn package_dir() -> String {
    let cmd = std::fs::read("/proc/self/cmdline").unwrap_or_default();
    let pkg = String::from_utf8_lossy(cmd.split(|&b| b == 0).next().unwrap_or_default()).into_owned();
    format!("/data/data/{pkg}/files/exvius")
}

/// The program that writes a file of a zip archive to its output.
pub fn unzip(pack: &str, file: &str) -> Command {
    let mut c = Command::new(if cfg!(target_os = "android") { "/system/bin/unzip" } else { "unzip" });
    c.args(["-p", pack, file]);
    c
}

/// The thread keys this library made. Rust never deletes its keys, and a process has only 128:
/// without this, about 20 agent replacements abort the game ("out of TLS keys").
#[cfg(target_os = "android")]
mod keys {
    use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};
    static KEYS: [AtomicU32; 32] = [const { AtomicU32::new(0) }; 32];
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    type Dtor = Option<unsafe extern "C" fn(*mut libc::c_void)>;
    unsafe extern "C" {
        fn __real_pthread_key_create(key: *mut libc::pthread_key_t, dtor: Dtor) -> i32;
    }
    /// Called in place of pthread_key_create (see build.rs). Must not use thread locals.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn __wrap_pthread_key_create(key: *mut libc::pthread_key_t, dtor: Dtor) -> i32 {
        let r = unsafe { __real_pthread_key_create(key, dtor) };
        if r == 0 {
            if let Some(slot) = KEYS.get(COUNT.fetch_add(1, Relaxed)) {
                slot.store(unsafe { *key } as u32, Relaxed);
            }
        }
        r
    }
    /// For the agent that replaces this one, once this one's thread has ended.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn ffbe_free_keys() {
        for k in &KEYS[..COUNT.swap(0, Relaxed).min(KEYS.len())] {
            unsafe { libc::pthread_key_delete(k.load(Relaxed) as libc::pthread_key_t) };
        }
    }
}

/// Unload the agents that this one replaces, which the runtime never does.
fn unload_replaced() {
    let agents = || std::fs::read_dir("/proc/self/task").into_iter().flatten().flatten().filter(|t| std::fs::read_to_string(t.path().join("comm")).is_ok_and(|c| c.trim() == THREAD)).count();
    let t0 = Instant::now();
    while agents() > 1 {
        if t0.elapsed() > Duration::from_secs(3) {
            return; // code of the old agent still runs
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut me: libc::Dl_info = unsafe { std::mem::zeroed() };
    if unsafe { libc::dladdr(unload_replaced as *const libc::c_void, &mut me) } == 0 || me.dli_fname.is_null() {
        return;
    }
    let me = unsafe { std::ffi::CStr::from_ptr(me.dli_fname) }.to_string_lossy();
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let old: std::collections::HashSet<&str> = maps.lines().filter_map(|l| l.find("/data/local/tmp/ff").map(|i| &l[i..])).filter(|f| f.ends_with(".so") && *f != me).collect();
    for path in old.into_iter().filter_map(|f| std::ffi::CString::new(f).ok()) {
        unsafe {
            let lib = libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_NOLOAD);
            if !lib.is_null() {
                let free_keys = libc::dlsym(lib, c"ffbe_free_keys".as_ptr());
                if !free_keys.is_null() {
                    std::mem::transmute::<*mut libc::c_void, unsafe extern "C" fn()>(free_keys)();
                }
                libc::dlclose(lib); // this reference
                libc::dlclose(lib); // the runtime's
            }
        }
    }
}

/// JVMTI entry point (`cmd activity attach-agent <pkg> <so>`).
/// # Safety
/// Called by ART.
#[no_mangle]
pub unsafe extern "C" fn Agent_OnAttach(vm: *mut jni_sys::JavaVM, _opt: *const std::ffi::c_char, _r: *mut u8) -> i32 {
    VM.store(vm, Ordering::Relaxed);
    let _ = std::thread::Builder::new().name(THREAD.into()).stack_size(8 << 20).spawn(move || {
        unload_replaced();
        crate::serve(crate::PORT, true); // nc closes its half after the request
    });
    0
}

