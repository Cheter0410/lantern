//! NDI output: a sender thread that sends the output picture at the chosen
//! frame rate, mixing transitions and blackouts itself so they stay smooth,
//! and the sound of the mixer with it.
//! The NDI runtime (from ndi.video, e.g. with NDI Tools) is loaded at run time.
#![allow(unsafe_code)]

use crate::audio::Mixer;
use crate::deck::Image;
use libloading::Library;
use std::ffi::{c_char, c_void, CString};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const WEBSITE: &str = "https://ndi.video/tools/";
/// The NDI licence asks for a link to it wherever NDI is chosen, and the trademark notice.
pub const SITE: &str = "https://ndi.video";
pub const TRADEMARK: &str = "NDI® is a registered trademark of Vizrt NDI AB.";
pub const LICENSE: &str = "https://ndi.link/ndisdk_license";

#[repr(C)]
struct SendCreate {
    name: *const c_char,
    groups: *const c_char,
    clock_video: bool,
    clock_audio: bool,
}

#[repr(C)]
struct VideoFrame {
    xres: i32,
    yres: i32,
    fourcc: u32,
    rate_n: i32,
    rate_d: i32,
    aspect: f32,
    format: i32,
    timecode: i64,
    data: *const u8,
    stride: i32,
    metadata: *const c_char,
    timestamp: i64,
}

/// NDIlib_audio_frame_v2_t: planar float.
#[repr(C)]
struct AudioFrame {
    sample_rate: i32,
    channels: i32,
    samples: i32,
    timecode: i64,
    data: *const f32,
    channel_stride: i32,
    metadata: *const c_char,
    timestamp: i64,
}

const FOURCC_RGBA: u32 = u32::from_le_bytes(*b"RGBA");
const FOURCC_RGBX: u32 = u32::from_le_bytes(*b"RGBX");
/// NDIlib_send_timecode_synthesize
const SYNTHESIZE: i64 = i64::MAX;

type Handle = *mut c_void;

struct Api {
    /// Keeps the runtime loaded (none: the stand-in of the tests).
    _lib: Option<Library>,
    send_create: unsafe extern "C" fn(*const SendCreate) -> Handle,
    send_video: unsafe extern "C" fn(Handle, *const VideoFrame),
    send_audio: unsafe extern "C" fn(Handle, *const AudioFrame),
    send_destroy: unsafe extern "C" fn(Handle),
    /// Receivers connected (older runtimes may not have it).
    send_connections: Option<unsafe extern "C" fn(Handle, u32) -> i32>,
}

// The library's functions may be called from any thread.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

#[cfg_attr(test, allow(dead_code))]
const LIB_NAME: &str = if cfg!(windows) {
    "Processing.NDI.Lib.x64.dll"
} else if cfg!(target_os = "macos") {
    "libndi.dylib"
} else {
    "libndi.so"
};

#[cfg_attr(test, allow(dead_code))]
fn candidates() -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(PathBuf::from))
    {
        if cfg!(target_os = "macos") {
            v.push(
                dir.join("../Frameworks")
                    .join(LIB_NAME)
                    .display()
                    .to_string(),
            );
        }
        v.push(dir.join(LIB_NAME).display().to_string());
    }
    for var in ["NDI_RUNTIME_DIR_V6", "NDI_RUNTIME_DIR_V5"] {
        if let Ok(dir) = std::env::var(var) {
            v.push(format!("{dir}/{LIB_NAME}"));
        }
    }
    if cfg!(windows) {
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            v.push(
                PathBuf::from(pf)
                    .join("NDI")
                    .join("NDI 6 Runtime")
                    .join("v6")
                    .join(LIB_NAME)
                    .display()
                    .to_string(),
            );
        }
    }
    if cfg!(target_os = "macos") {
        v.push("/usr/local/lib/libndi.dylib".into());
        v.push("/Library/NDI SDK for Apple/lib/macOS/libndi.dylib".into());
        v.push(
            "/Applications/NDI Video Monitor.app/Contents/Frameworks/libndi_advanced.dylib".into(),
        );
    }
    if cfg!(target_os = "linux") {
        v.push("libndi.so.6".into());
        v.push("libndi.so.5".into());
    }
    v.push(LIB_NAME.into());
    v
}

#[cfg(test)]
fn load() -> Result<Api, String> {
    Ok(fake::api())
}

#[cfg(not(test))]
fn load() -> Result<Api, String> {
    for path in candidates() {
        // SAFETY: loading the NDI runtime and looking up its documented C functions.
        unsafe {
            let Ok(lib) = Library::new(&path) else {
                continue;
            };
            macro_rules! sym {
                ($n:literal) => {
                    match lib.get($n) {
                        Ok(s) => *s,
                        Err(e) => return Err(format!("NDI library incomplete: {e}")),
                    }
                };
            }
            let init: unsafe extern "C" fn() -> bool = sym!(b"NDIlib_initialize\0");
            if !init() {
                return Err("NDI does not run on this processor".into());
            }
            return Ok(Api {
                send_create: sym!(b"NDIlib_send_create\0"),
                send_video: sym!(b"NDIlib_send_send_video_v2\0"),
                send_audio: sym!(b"NDIlib_send_send_audio_v2\0"),
                send_destroy: sym!(b"NDIlib_send_destroy\0"),
                send_connections: lib
                    .get(b"NDIlib_send_get_no_connections\0")
                    .ok()
                    .map(|s| *s),
                _lib: Some(lib),
            });
        }
    }
    Err("NDI runtime not found – install NDI Tools from ndi.video and restart Lantern.".into())
}

/// What the output shows, with the timing to animate it.
#[derive(Clone)]
pub struct Scene {
    pub previous: Option<Image>,
    pub current: Option<Image>,
    pub since: Instant,
    pub fade: f32,
    /// How `current` comes (none: a fade).
    pub motion: Option<Arc<crate::motion::Motion>>,
    pub black_from: f32,
    pub black_to: f32,
    pub black_since: Instant,
    pub black_fade: f32,
    /// Video frames over the slides: picture and pixel position.
    pub previous_video: Option<(Image, (u32, u32))>,
    pub current_video: Option<(Image, (u32, u32))>,
    /// Over the slides, the last one on top; under the blackout.
    pub over: Vec<crate::graphics::Over>,
    /// The test picture instead of the slides (and the timecode to show).
    pub test: Option<(crate::testpattern::Info, Option<String>)>,
}

impl Scene {
    pub fn mix(&self) -> f32 {
        if self.fade <= 0.0 {
            1.0
        } else {
            (self.since.elapsed().as_secs_f32() / self.fade).clamp(0.0, 1.0)
        }
    }
    /// Like `mix`, but it goes on past 1 while something moves without end.
    fn time(&self) -> f32 {
        if self.endless() && self.fade > 0.0 {
            self.since.elapsed().as_secs_f32() / self.fade
        } else {
            self.mix()
        }
    }
    fn endless(&self) -> bool {
        self.motion.as_ref().is_some_and(|m| m.endless)
    }
    pub fn black(&self) -> f32 {
        let t =
            (self.black_since.elapsed().as_secs_f32() / self.black_fade.max(0.001)).clamp(0.0, 1.0);
        self.black_from + (self.black_to - self.black_from) * t
    }
}

/// The picture of a scene with a motion in it at `mix`.
fn compose_motion(
    s: &Scene,
    m: &crate::motion::Motion,
    mix: f32,
    w: u32,
    h: u32,
    out: &mut Vec<u8>,
) {
    use crate::motion::{draw, Src};
    let part = |v: &Option<(Image, (u32, u32))>| {
        v.as_ref().map(|(i, (x, y))| {
            let (x, y) = (*x as f32, *y as f32);
            let (w, h) = (w as f32, h as f32);
            [x / w, y / h, (x + i.w as f32) / w, (y + i.h as f32) / h]
        })
    };
    let parts = m.frame_with(
        mix,
        w as f32 / h as f32,
        part(&s.previous_video),
        part(&s.current_video),
    );
    let pic = |src| match src {
        Src::Prev => s.previous.as_ref(),
        Src::Cur => s.current.as_ref(),
        Src::Pic(i) => m.pics.get(i).map(|p| &p.image),
        Src::PrevVideo => s.previous_video.as_ref().map(|v| &v.0),
        Src::CurVideo => s.current_video.as_ref().map(|v| &v.0),
    };
    draw(&parts, m.area, pic, s.black(), w, h, out);
}

/// `out = (a·(1-m) + b·m)·(1-black)`; a missing picture is black.
pub fn compose(
    a: Option<&Image>,
    b: Option<&Image>,
    m: f32,
    black: f32,
    w: u32,
    h: u32,
    out: &mut Vec<u8>,
) {
    let n = (w * h * 4) as usize;
    out.resize(n, 0);
    let (a, b) = (
        a.filter(|i| i.w == w && i.h == h),
        b.filter(|i| i.w == w && i.h == h),
    );
    let ka = ((1.0 - m) * (1.0 - black) * 256.0) as u32;
    let kb = (m * (1.0 - black) * 256.0) as u32;
    match (a, b) {
        (_, Some(b)) if ka == 0 && kb == 256 => out.copy_from_slice(&b.rgba),
        _ => {
            let za = vec![];
            let zb = vec![];
            let pa: &[u8] = a.map(|i| i.rgba.as_slice()).unwrap_or(&za);
            let pb: &[u8] = b.map(|i| i.rgba.as_slice()).unwrap_or(&zb);
            for (i, o) in out.iter_mut().enumerate() {
                if i % 4 == 3 {
                    *o = 255;
                    continue;
                }
                let va = pa.get(i).map_or(0, |v| u32::from(*v));
                let vb = pb.get(i).map_or(0, |v| u32::from(*v));
                *o = ((va * ka + vb * kb) >> 8).min(255) as u8;
            }
        }
    }
}

/// The highest frame rate sent.
pub const MAX_FPS: u32 = 120;

/// A source on its way out. The next one under the same name waits for it: with both there at
/// once NDI would call the new one "name (2)", and receivers would lose the picture.
pub type Closing = std::thread::JoinHandle<()>;

fn wait_for(before: Option<Closing>) {
    if let Some(b) = before {
        let _ = b.join();
    }
}

pub struct Sender {
    thread: Option<Closing>,
    failed: Arc<AtomicBool>,
    scene: Arc<Mutex<Option<Scene>>>,
    stop: Arc<AtomicBool>,
    /// Receivers watching (-1: not known yet or the runtime can't say).
    receivers: Arc<AtomicI32>,
    pub name: String,
    pub size: (u32, u32),
    pub fps: u32,
}

impl Drop for Sender {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

static API: Mutex<Option<Result<Arc<Api>, String>>> = Mutex::new(None);

fn api() -> Result<Arc<Api>, String> {
    let mut g = API.lock().map_err(|_| "NDI".to_string())?;
    g.get_or_insert_with(|| load().map(Arc::new)).clone()
}

impl Sender {
    pub fn start(
        name: &str,
        w: u32,
        h: u32,
        fps: u32,
        mixer: Arc<Mixer>,
        before: Option<Closing>,
    ) -> Result<Sender, String> {
        let api = api()?;
        let scene: Arc<Mutex<Option<Scene>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (scene2, stop2) = (scene.clone(), stop.clone());
        let receivers = Arc::new(AtomicI32::new(-1));
        let receivers2 = receivers.clone();
        let cname = CString::new(name).map_err(|_| "Invalid NDI name")?;
        let fps = fps.clamp(1, MAX_FPS);
        let failed = Arc::new(AtomicBool::new(false));
        let failed2 = failed.clone();
        let thread = std::thread::Builder::new()
            .name("lantern-ndi".into())
            .spawn(move || {
                wait_for(before);
                let cfg = SendCreate {
                    name: cname.as_ptr(),
                    groups: std::ptr::null(),
                    clock_video: true,
                    clock_audio: false,
                };
                // SAFETY: valid settings; the sender is destroyed below.
                let snd = unsafe { (api.send_create)(&cfg) };
                if snd.is_null() {
                    failed2.store(true, Ordering::Relaxed);
                    return;
                }
                let mut buf: Vec<u8> = Vec::new();
                let mut planar: Vec<f32> = Vec::new();
                let mut pattern = crate::testpattern::Pattern::default();
                let mut test_frame: u64 = 0;
                let mut counted = Instant::now() - Duration::from_secs(10);
                while !stop2.load(Ordering::Relaxed) {
                    if let Some(f) = api
                        .send_connections
                        .filter(|_| counted.elapsed().as_secs() >= 1)
                    {
                        counted = Instant::now();
                        // SAFETY: `snd` is alive; timeout 0 does not wait.
                        receivers2.store(unsafe { f(snd, 0) }, Ordering::Relaxed);
                    }
                    let s = scene2.lock().ok().and_then(|s| s.clone());
                    let with = |pic: &Option<Image>, v: &Option<(Image, (u32, u32))>| match (pic, v)
                    {
                        (Some(p), Some((f, at))) => Some(crate::media::paste(p, f, *at)),
                        (p, _) => p.clone(),
                    };
                    let over = s.as_ref().filter(|s| s.test.is_none());
                    let bright = over.map_or(1.0, |s| 1.0 - s.black());
                    let over = over.map(|s| s.over.clone()).unwrap_or_default();
                    match s {
                        Some(Scene {
                            test: Some((info, tc)),
                            ..
                        }) if info.w == w && info.h == h => {
                            pattern.draw(
                                &info,
                                &crate::testpattern::Live {
                                    frame: test_frame,
                                    time_of_day: crate::testpattern::time_of_day(),
                                    timecode: tc,
                                },
                            );
                            test_frame += 1;
                            buf.clear();
                            buf.extend_from_slice(pattern.pixels());
                        }
                        Some(Scene {
                            motion: Some(ref m),
                            ..
                        }) if s.as_ref().is_some_and(|s| s.mix() < 1.0 || s.endless()) => {
                            if let Some(s) = &s {
                                compose_motion(s, m, s.time(), w, h, &mut buf);
                            }
                        }
                        Some(s) => compose(
                            with(&s.previous, &s.previous_video).as_ref(),
                            with(&s.current, &s.current_video).as_ref(),
                            s.mix(),
                            s.black(),
                            w,
                            h,
                            &mut buf,
                        ),
                        None => compose(None, None, 1.0, 1.0, w, h, &mut buf),
                    }
                    for o in &over {
                        crate::graphics::lay_over(&mut buf, w, h, o, bright);
                    }
                    let f = VideoFrame {
                        xres: w as i32,
                        yres: h as i32,
                        fourcc: FOURCC_RGBX,
                        rate_n: (fps * 1000) as i32,
                        rate_d: 1000,
                        aspect: w as f32 / h as f32,
                        format: 1, // progressive
                        timecode: SYNTHESIZE,
                        data: buf.as_ptr(),
                        stride: (w * 4) as i32,
                        metadata: std::ptr::null(),
                        timestamp: 0,
                    };
                    // SAFETY: the frame points into `buf`, alive during the
                    // (synchronous, clocked) call.
                    unsafe { (api.send_video)(snd, &f) };
                    // The sound mixed since the last frame, left then right.
                    let a = mixer.take_tap();
                    let n = a.len() / 2;
                    if n > 0 {
                        planar.clear();
                        planar.extend(a.iter().step_by(2));
                        planar.extend(a.iter().skip(1).step_by(2));
                        let af = AudioFrame {
                            sample_rate: mixer.rate() as i32,
                            channels: 2,
                            samples: n as i32,
                            timecode: SYNTHESIZE,
                            data: planar.as_ptr(),
                            channel_stride: (n * 4) as i32,
                            metadata: std::ptr::null(),
                            timestamp: 0,
                        };
                        // SAFETY: the frame points into `planar`, alive during the call.
                        unsafe { (api.send_audio)(snd, &af) };
                    }
                }
                // SAFETY: created above, no longer used.
                unsafe { (api.send_destroy)(snd) };
            })
            .map_err(|e| e.to_string())?;
        Ok(Sender {
            thread: Some(thread),
            failed,
            scene,
            stop,
            receivers,
            name: name.to_string(),
            size: (w, h),
            fps,
        })
    }

    /// Stop sending; the source is gone when the thread is.
    pub fn close(mut self) -> Option<Closing> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take()
    }

    /// NDI would not make the source.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// Receivers watching, when the runtime says.
    pub fn receivers(&self) -> Option<u32> {
        u32::try_from(self.receivers.load(Ordering::Relaxed)).ok()
    }

    pub fn set(&self, s: Scene) {
        if let Ok(mut g) = self.scene.lock() {
            *g = Some(s);
        }
    }
}

/// Pictures one over the other.
type Pile = Arc<Vec<crate::graphics::Over>>;

/// Sends ready-made pictures (the stage display, the preview) as an NDI source: always the newest one, as often
/// as `fps` says. Without receivers nothing goes over the network.
pub struct FrameSender {
    thread: Option<Closing>,
    failed: Arc<AtomicBool>,
    frame: Arc<Mutex<Option<Arc<Vec<u8>>>>>,
    /// Pictures to lay over nothing instead (see-through).
    over: Arc<Mutex<Pile>>,
    stop: Arc<AtomicBool>,
    receivers: Arc<AtomicI32>,
    pub name: String,
    pub size: (u32, u32),
}

impl Drop for FrameSender {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl FrameSender {
    pub fn start(
        name: &str,
        w: u32,
        h: u32,
        fps: u32,
        see_through: bool,
        before: Option<Closing>,
    ) -> Result<FrameSender, String> {
        let api = api()?;
        let frame: Arc<Mutex<Option<Arc<Vec<u8>>>>> = Arc::default();
        let over: Arc<Mutex<Pile>> = Arc::default();
        let over2 = over.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let receivers = Arc::new(AtomicI32::new(-1));
        let (frame2, stop2, receivers2) = (frame.clone(), stop.clone(), receivers.clone());
        let cname = CString::new(name).map_err(|_| "Invalid NDI name")?;
        let fps = fps.clamp(1, 60);
        let failed = Arc::new(AtomicBool::new(false));
        let failed2 = failed.clone();
        let thread = std::thread::Builder::new()
            .name("lantern-ndi-stage".into())
            .spawn(move || {
                wait_for(before);
                let cfg = SendCreate {
                    name: cname.as_ptr(),
                    groups: std::ptr::null(),
                    clock_video: true,
                    clock_audio: false,
                };
                // SAFETY: valid settings; the sender is destroyed below.
                let snd = unsafe { (api.send_create)(&cfg) };
                if snd.is_null() {
                    failed2.store(true, Ordering::Relaxed);
                    return;
                }
                // Nothing to show: black, or see-through.
                let black = Arc::new(if see_through {
                    vec![0; (w * h * 4) as usize]
                } else {
                    compose_black(w, h)
                });
                let fourcc = if see_through {
                    FOURCC_RGBA
                } else {
                    FOURCC_RGBX
                };
                // Put together here, not in the thread that draws the outputs.
                let mut pile: Pile = Arc::default();
                let mut composed = black.clone();
                let mut counted = Instant::now() - Duration::from_secs(10);
                while !stop2.load(Ordering::Relaxed) {
                    if let Some(f) = api
                        .send_connections
                        .filter(|_| counted.elapsed().as_secs() >= 1)
                    {
                        counted = Instant::now();
                        // SAFETY: `snd` is alive; timeout 0 does not wait.
                        receivers2.store(unsafe { f(snd, 0) }, Ordering::Relaxed);
                    }
                    if see_through {
                        let now = over2.lock().map(|o| o.clone()).unwrap_or_default();
                        if !Arc::ptr_eq(&now, &pile) {
                            let mut px = vec![0u8; (w * h * 4) as usize];
                            for o in now.iter() {
                                crate::graphics::lay_over(&mut px, w, h, o, 1.0);
                            }
                            crate::graphics::straight(&mut px);
                            composed = Arc::new(px);
                            pile = now;
                        }
                    }
                    let pic = frame2
                        .lock()
                        .ok()
                        .and_then(|f| f.clone())
                        .filter(|p| p.len() == (w * h * 4) as usize)
                        .unwrap_or_else(|| composed.clone());
                    let f = VideoFrame {
                        xres: w as i32,
                        yres: h as i32,
                        fourcc,
                        rate_n: (fps * 1000) as i32,
                        rate_d: 1000,
                        aspect: w as f32 / h as f32,
                        format: 1, // progressive
                        timecode: SYNTHESIZE,
                        data: pic.as_ptr(),
                        stride: (w * 4) as i32,
                        metadata: std::ptr::null(),
                        timestamp: 0,
                    };
                    // SAFETY: the frame points into `pic`, alive during the (synchronous,
                    // clocked) call.
                    unsafe { (api.send_video)(snd, &f) };
                }
                // SAFETY: created above, no longer used.
                unsafe { (api.send_destroy)(snd) };
            })
            .map_err(|e| e.to_string())?;
        Ok(FrameSender {
            thread: Some(thread),
            failed,
            frame,
            over,
            stop,
            receivers,
            name: name.to_string(),
            size: (w, h),
        })
    }

    /// Stop sending; the source is gone when the thread is.
    pub fn close(mut self) -> Option<Closing> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take()
    }

    /// NDI would not make the source.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// Receivers watching, when the runtime says.
    pub fn receivers(&self) -> Option<u32> {
        u32::try_from(self.receivers.load(Ordering::Relaxed)).ok()
    }

    /// What to send from now on, laid over nothing.
    pub fn set_over(&self, o: Vec<crate::graphics::Over>) {
        if let Ok(mut now) = self.over.lock() {
            *now = Arc::new(o);
        }
    }

    /// The next picture to send (RGBA, `size`).
    pub fn set(&self, rgba: Arc<Vec<u8>>) {
        if let Ok(mut g) = self.frame.lock() {
            *g = Some(rgba);
        }
    }

    /// Nothing to show: black.
    pub fn clear(&self) {
        if let Ok(mut g) = self.frame.lock() {
            *g = None;
        }
    }
}

fn compose_black(w: u32, h: u32) -> Vec<u8> {
    let mut v = Vec::new();
    compose(None, None, 1.0, 1.0, w, h, &mut v);
    v
}

/// Stands in for the NDI runtime in tests: nothing goes out on the network, and the tests see
/// which senders there were and what they sent.
#[cfg(test)]
pub mod fake {
    use super::{AudioFrame, Handle, SendCreate, VideoFrame};
    use std::ffi::CStr;
    use std::sync::Mutex;

    #[derive(Clone, Default, Debug)]
    pub struct Source {
        pub name: String,
        /// Senders made under this name, there now, and the most at once.
        pub made: usize,
        pub alive: usize,
        pub most: usize,
        /// Pictures sent, and how many of them were all black.
        pub sent: usize,
        pub black: usize,
        pub size: (i32, i32),
    }

    static SOURCES: Mutex<Vec<Source>> = Mutex::new(Vec::new());

    fn with<T>(f: impl FnOnce(&mut Vec<Source>) -> T) -> T {
        f(&mut SOURCES.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn source(name: &str) -> Source {
        with(|s| s.iter().find(|x| x.name == name).cloned()).unwrap_or_default()
    }

    unsafe extern "C" fn create(c: *const SendCreate) -> Handle {
        // SAFETY: called with valid settings, as the real one.
        let name = unsafe { CStr::from_ptr((*c).name) }
            .to_string_lossy()
            .to_string();
        let i = with(|s| {
            let i = s.iter().position(|x| x.name == name).unwrap_or_else(|| {
                s.push(Source {
                    name,
                    ..Source::default()
                });
                s.len() - 1
            });
            s[i].made += 1;
            s[i].alive += 1;
            s[i].most = s[i].most.max(s[i].alive);
            i
        });
        (i + 1) as Handle
    }

    unsafe extern "C" fn video(h: Handle, f: *const VideoFrame) {
        // SAFETY: a valid frame, as for the real one.
        let (f, px) = unsafe {
            let f = &*f;
            let n = (f.stride * f.yres) as usize;
            (f, std::slice::from_raw_parts(f.data, n))
        };
        // Every 97th pixel is enough to tell a slide from black.
        let black = px
            .chunks_exact(4)
            .step_by(97)
            .all(|p| p[0] < 8 && p[1] < 8 && p[2] < 8);
        with(|s| {
            let s = &mut s[h as usize - 1];
            s.sent += 1;
            s.black += usize::from(black);
            s.size = (f.xres, f.yres);
        });
        std::thread::sleep(std::time::Duration::from_secs_f64(
            f64::from(f.rate_d) / f64::from(f.rate_n.max(1)),
        ));
    }

    unsafe extern "C" fn audio(_: Handle, _: *const AudioFrame) {}

    unsafe extern "C" fn destroy(h: Handle) {
        with(|s| s[h as usize - 1].alive -= 1);
    }

    unsafe extern "C" fn connections(_: Handle, _: u32) -> i32 {
        1
    }

    pub(super) fn api() -> super::Api {
        super::Api {
            _lib: None,
            send_create: create,
            send_video: video,
            send_audio: audio,
            send_destroy: destroy,
            send_connections: Some(connections),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn img(v: u8) -> Image {
        Image {
            w: 2,
            h: 1,
            rgba: Arc::new(vec![v, v, v, 255, v, v, v, 255]),
        }
    }

    #[test]
    fn mixes_and_blacks_out() {
        let mut out = Vec::new();
        compose(Some(&img(0)), Some(&img(200)), 0.5, 0.0, 2, 1, &mut out);
        assert_eq!(out[0], 100);
        assert_eq!(out[3], 255);
        compose(Some(&img(0)), Some(&img(200)), 1.0, 0.0, 2, 1, &mut out);
        assert_eq!(out[0], 200);
        compose(None, Some(&img(200)), 1.0, 1.0, 2, 1, &mut out);
        assert_eq!(out[0], 0);
        // A picture of the wrong size counts as black.
        compose(None, Some(&img(200)), 1.0, 0.0, 4, 1, &mut out);
        assert_eq!(out.len(), 16);
        assert_eq!(out[0], 0);
    }
}
