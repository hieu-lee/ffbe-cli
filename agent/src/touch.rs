//! Touch input injected straight into the cocos2d GL view as MotionEvents, in the same
//! surface coordinates the snapshot reports. This avoids guessing display rotation, window
//! position, or how a stale GL frame sits on the display.

use jni_sys::{jclass, jmethodID, jobject, jvalue, JNIEnv, JavaVM, JNI_OK};
use std::ffi::CString;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::Duration;

static VM: AtomicPtr<JavaVM> = AtomicPtr::new(std::ptr::null_mut());

pub fn init(vm: *mut JavaVM) {
    VM.store(vm, Ordering::Relaxed);
}

macro_rules! jni {
    ($env:expr, $f:ident $(, $a:expr)*) => {
        unsafe { (**$env).$f.expect(stringify!($f))($env $(, $a)*) }
    };
}

fn cs(s: &str) -> CString {
    CString::new(s).unwrap_or_default()
}

/// JNI handles resolved once per agent thread (global refs, released on drop). The view is
/// looked up on every gesture, so a recreated activity is picked up.
pub struct Jni { env: *mut JNIEnv, glv: jclass, instance: jmethodID, on_touch: jmethodID, event: jclass, obtain: jmethodID, recycle: jmethodID, clock: jclass, uptime: jmethodID }

impl Jni {
    /// Attach this thread to the VM and resolve the classes and methods used.
    pub fn new() -> Result<Jni, String> {
        let vm = VM.load(Ordering::Relaxed);
        if vm.is_null() {
            return Err("no VM".into());
        }
        let mut env: *mut JNIEnv = std::ptr::null_mut();
        let attach = unsafe { (**vm).AttachCurrentThreadAsDaemon.expect("attach")(vm, (&mut env as *mut *mut JNIEnv).cast(), std::ptr::null_mut()) };
        if attach != JNI_OK || env.is_null() {
            return Err("attach failed".into());
        }
        // Every local reference made here dies with this frame; only globals survive.
        if jni!(env, PushLocalFrame, 32) != 0 {
            return Err("no local frame".into());
        }
        let r = Resolver { env }.resolve();
        jni!(env, PopLocalFrame, std::ptr::null_mut());
        r
    }

    fn now(&self) -> i64 {
        jni!(self.env, CallStaticLongMethodA, self.clock, self.uptime, std::ptr::null())
    }

    /// Deliver one MotionEvent (0 down, 1 up, 2 move) at surface point (x, y).
    fn send(&self, view: jobject, down: i64, action: i32, x: f32, y: f32) -> Result<(), String> {
        let j = Resolver { env: self.env };
        let args = [jvalue { j: down }, jvalue { j: self.now() }, jvalue { i: action }, jvalue { f: x }, jvalue { f: y }, jvalue { i: 0 }];
        let ev = j.nonnull(jni!(self.env, CallStaticObjectMethodA, self.event, self.obtain, args.as_ptr()), "obtain")?;
        jni!(self.env, CallBooleanMethodA, view, self.on_touch, [jvalue { l: ev }].as_ptr());
        let r = j.check();
        jni!(self.env, CallVoidMethodA, ev, self.recycle, std::ptr::null());
        jni!(self.env, DeleteLocalRef, ev);
        r.and(j.check())
    }

    /// Hold a drag from `from` to `to` (like a virtual pad) while `hold` returns true (it is
    /// polled every 50ms), then release.
    pub fn drag_while(&self, from: (f32, f32), to: (f32, f32), mut hold: impl FnMut() -> bool) -> Result<(), String> {
        let j = Resolver { env: self.env };
        let view = j.nonnull(jni!(self.env, CallStaticObjectMethodA, self.glv, self.instance, std::ptr::null()), "no game view")?;
        let down = self.now();
        let r = (|| {
            self.send(view, down, 0, from.0, from.1)?;
            for i in 1..=5 {
                std::thread::sleep(Duration::from_millis(16));
                let f = i as f32 / 5.0;
                self.send(view, down, 2, from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f)?;
            }
            while hold() {
                std::thread::sleep(Duration::from_millis(50));
                self.send(view, down, 2, to.0, to.1)?;
            }
            self.send(view, down, 1, to.0, to.1)
        })();
        jni!(self.env, DeleteLocalRef, view);
        r
    }

    /// Press at `from`, move to `to` over `ms` milliseconds (staying put for a tap or hold),
    /// then release.
    pub fn gesture(&self, from: (f32, f32), to: (f32, f32), ms: u64) -> Result<(), String> {
        let j = Resolver { env: self.env };
        let view = j.nonnull(jni!(self.env, CallStaticObjectMethodA, self.glv, self.instance, std::ptr::null()), "no game view")?;
        let down = self.now();
        let r = (|| {
            self.send(view, down, 0, from.0, from.1)?;
            const STEPS: u64 = 10;
            for i in 1..=STEPS {
                std::thread::sleep(Duration::from_millis(ms / STEPS));
                let f = i as f32 / STEPS as f32;
                if from != to {
                    self.send(view, down, 2, from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f)?;
                }
            }
            self.send(view, down, 1, to.0, to.1)
        })();
        jni!(self.env, DeleteLocalRef, view);
        r
    }
}

impl Drop for Jni {
    /// Release the globals and detach (a thread must not exit while still attached).
    fn drop(&mut self) {
        for g in [self.glv, self.event, self.clock] {
            jni!(self.env, DeleteGlobalRef, g);
        }
        let vm = VM.load(Ordering::Relaxed);
        if !vm.is_null() {
            unsafe { (**vm).DetachCurrentThread.expect("detach")(vm) };
        }
    }
}

/// JNI lookups with Java exceptions turned into errors (and cleared).
struct Resolver { env: *mut JNIEnv }

impl Resolver {
    fn resolve(&self) -> Result<Jni, String> {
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
        Ok(Jni {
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
