//! Windows Media Foundation RGB32 decoder and independent bounded video producer.
use crate::{
    model::{fit_quality, Frame},
    win::{self, check, guid, release, slot, wide, wide_path, Guid},
};
use std::{
    cell::Cell,
    ffi::c_void,
    path::{Path, PathBuf},
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        Arc, Condvar, Mutex, Weak,
    },
    thread,
    time::{Duration, Instant},
};
type Hr = i32;
#[link(name = "mfplat")]
extern "system" {
    fn MFStartup(version: u32, flags: u32) -> Hr;
    fn MFShutdown() -> Hr;
    fn MFCreateAttributes(p: *mut *mut c_void, count: u32) -> Hr;
    fn MFCreateMediaType(p: *mut *mut c_void) -> Hr;
}
#[link(name = "mfreadwrite")]
extern "system" {
    fn MFCreateSourceReaderFromURL(
        url: *const u16,
        attrs: *mut c_void,
        reader: *mut *mut c_void,
    ) -> Hr;
}
#[link(name = "winmm")]
extern "system" {
    fn mciSendStringW(command: *const u16, result: *mut u16, len: u32, callback: isize) -> u32;
}
const VIDEO_STREAM: u32 = 0xfffffffc;
const ALL_STREAMS: u32 = 0xfffffffe;
const PROCESSING: Guid = guid(
    0xfb394f3d,
    0xccf1,
    0x42ee,
    [0xbb, 0xb3, 0xf9, 0xb8, 0x45, 0xd5, 0x68, 0x1d],
);
const MAJOR: Guid = guid(
    0x48eba18e,
    0xf8c9,
    0x4687,
    [0xbf, 0x11, 0x0a, 0x74, 0xc9, 0xf9, 0x6a, 0x8f],
);
const SUBTYPE: Guid = guid(
    0xf7e34c9a,
    0x42e8,
    0x4714,
    [0xb7, 0x4b, 0xcb, 0x29, 0xd7, 0x2c, 0x35, 0xe5],
);
const VIDEO: Guid = guid(
    0x73646976,
    0,
    0x0010,
    [0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71],
);
const RGB32: Guid = guid(
    0x00000016,
    0,
    0x0010,
    [0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71],
);
const FRAME_SIZE: Guid = guid(
    0x1652c33d,
    0xd6b2,
    0x4012,
    [0xb8, 0x34, 0x72, 0x03, 0x08, 0x49, 0xa3, 0x7d],
);
const STRIDE: Guid = guid(
    0x644b4e48,
    0x1e02,
    0x4516,
    [0xb0, 0xeb, 0xc0, 0x1c, 0xa9, 0xd4, 0x9a, 0xc6],
);
const FRAME_RATE: Guid = guid(
    0xc459a2e8,
    0x3d2c,
    0x4e44,
    [0xb1, 0x32, 0xfe, 0xe5, 0x15, 0x6c, 0x7b, 0xb0],
);
const GUID_NULL: Guid = guid(0, 0, 0, [0; 8]);
#[repr(C)]
struct Variant {
    vt: u16,
    reserved: [u16; 3],
    value: i64,
    tail: u64,
}
struct Ptr(*mut c_void);
impl Ptr {
    fn empty() -> Self {
        Self(null_mut())
    }
}
impl Drop for Ptr {
    fn drop(&mut self) {
        unsafe { release(self.0) }
    }
}
struct Mf;
impl Mf {
    fn new() -> Result<Self, String> {
        check(
            unsafe { MFStartup(0x00020070, 0) },
            "Media Foundation startup",
        )?;
        Ok(Self)
    }
}
impl Drop for Mf {
    fn drop(&mut self) {
        unsafe { MFShutdown() };
    }
}
pub struct Decoder {
    reader: Ptr,
    pub width: u32,
    pub height: u32,
    stride: i32,
    pub fps: f64,
    _mf: Mf,
    _com: win::Com,
}
impl Decoder {
    pub fn open(path: &Path) -> Result<Self, String> {
        let com = win::Com::new(false)?;
        let mf = Mf::new()?;
        let mut attrs = Ptr::empty();
        let mut reader = Ptr::empty();
        let mut media = Ptr::empty();
        let mut actual = Ptr::empty();
        unsafe {
            check(MFCreateAttributes(&mut attrs.0, 1), "Video attributes")?;
            let set_u32: unsafe extern "system" fn(*mut c_void, *const Guid, u32) -> Hr =
                slot(attrs.0, 21);
            check(set_u32(attrs.0, &PROCESSING, 1), "Enable RGB conversion")?;
            check(
                MFCreateSourceReaderFromURL(wide_path(path).as_ptr(), attrs.0, &mut reader.0),
                "Open local video",
            )?;
            let select: unsafe extern "system" fn(*mut c_void, u32, i32) -> Hr = slot(reader.0, 4);
            check(select(reader.0, ALL_STREAMS, 0), "Clear stream selection")?;
            check(select(reader.0, VIDEO_STREAM, 1), "Select video stream")?;
            check(MFCreateMediaType(&mut media.0), "Video media type")?;
            let set_guid: unsafe extern "system" fn(*mut c_void, *const Guid, *const Guid) -> Hr =
                slot(media.0, 24);
            check(set_guid(media.0, &MAJOR, &VIDEO), "Video major type")?;
            check(set_guid(media.0, &SUBTYPE, &RGB32), "RGB32 subtype")?;
            let set_type: unsafe extern "system" fn(*mut c_void, u32, *mut u32, *mut c_void) -> Hr =
                slot(reader.0, 7);
            check(
                set_type(reader.0, VIDEO_STREAM, null_mut(), media.0),
                "Set decoded video format",
            )?;
            let get_type: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> Hr =
                slot(reader.0, 6);
            check(
                get_type(reader.0, VIDEO_STREAM, &mut actual.0),
                "Read decoded video format",
            )?;
            let get_u64: unsafe extern "system" fn(*mut c_void, *const Guid, *mut u64) -> Hr =
                slot(actual.0, 8);
            let mut size = 0;
            check(get_u64(actual.0, &FRAME_SIZE, &mut size), "Read frame size")?;
            let width = (size >> 32) as u32;
            let height = size as u32;
            if width == 0 || height == 0 || width > 8192 || height > 8192 {
                return Err("Unsupported video dimensions".into());
            }
            let get_u32: unsafe extern "system" fn(*mut c_void, *const Guid, *mut u32) -> Hr =
                slot(actual.0, 7);
            let mut raw_stride = 0;
            let mut stride = if get_u32(actual.0, &STRIDE, &mut raw_stride) >= 0 {
                raw_stride as i32
            } else {
                (width * 4) as i32
            };
            if stride.unsigned_abs() < width * 4 {
                stride = (width * 4) as i32
            }
            let mut rate = 0;
            let fps = if get_u64(actual.0, &FRAME_RATE, &mut rate) >= 0 && rate as u32 != 0 {
                (rate >> 32) as f64 / (rate as u32) as f64
            } else {
                30.0
            };
            let fps = fps.clamp(1.0, 400.0);
            win::log(&format!(
                "Media Foundation RGB32 {width}x{height}, stride={stride}, fps={fps:.1}"
            ));
            Ok(Self {
                reader,
                width,
                height,
                stride,
                fps,
                _mf: mf,
                _com: com,
            })
        }
    }
    pub fn next_frame(&mut self) -> Result<Frame, String> {
        self.read_frame(true, None, None)?.ok_or_else(|| "No frame".into())
    }
    // Dropped output frames still advance the video timeline, without RGB copying.
    fn read_frame(&mut self, output: bool, quality: Option<u32>, max_size: Option<u32>) -> Result<Option<Frame>, String> {
        for _ in 0..12 {
            let mut sample = Ptr::empty();
            let mut actual = 0;
            let mut flags = 0;
            let mut timestamp = 0;
            unsafe {
                let read: unsafe extern "system" fn(
                    *mut c_void,
                    u32,
                    u32,
                    *mut u32,
                    *mut u32,
                    *mut i64,
                    *mut *mut c_void,
                ) -> Hr = slot(self.reader.0, 9);
                check(
                    read(
                        self.reader.0,
                        VIDEO_STREAM,
                        0,
                        &mut actual,
                        &mut flags,
                        &mut timestamp,
                        &mut sample.0,
                    ),
                    "Decode video frame",
                )?;
                if flags & 2 != 0 {
                    let seek: unsafe extern "system" fn(
                        *mut c_void,
                        *const Guid,
                        *const Variant,
                    ) -> Hr = slot(self.reader.0, 8);
                    let pos = Variant {
                        vt: 20,
                        reserved: [0; 3],
                        value: 0,
                        tail: 0,
                    };
                    check(seek(self.reader.0, &GUID_NULL, &pos), "Loop video")?;
                    continue;
                }
                if sample.0.is_null() {
                    continue;
                }
                if !output {
                    return Ok(None);
                }
                let mut buffer = Ptr::empty();
                let contiguous: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr =
                    slot(sample.0, 41);
                check(contiguous(sample.0, &mut buffer.0), "Get contiguous frame")?;
                let lock: unsafe extern "system" fn(
                    *mut c_void,
                    *mut *mut u8,
                    *mut u32,
                    *mut u32,
                ) -> Hr = slot(buffer.0, 3);
                let unlock: unsafe extern "system" fn(*mut c_void) -> Hr = slot(buffer.0, 4);
                let mut data = null_mut();
                let mut capacity = 0;
                let mut length = 0;
                check(
                    lock(buffer.0, &mut data, &mut capacity, &mut length),
                    "Lock video pixels",
                )?;
                let stride = self.stride.unsigned_abs() as usize;
                let result = if data.is_null() || stride * self.height as usize > length as usize {
                    Err("Video frame stride is invalid".into())
                } else {
                    let (mut w, mut h) = quality.map(|q| fit_quality(self.width, self.height, q)).unwrap_or((self.width, self.height));
                    // Small preview textures are sampled directly from the decoded image,
                    // instead of allocating and resizing an intermediate high-resolution image.
                    if let Some(max) = max_size {
                        let scale = (max as f64 / w.max(h) as f64).min(1.0);
                        w = (w as f64 * scale).round().max(1.0) as u32;
                        h = (h as f64 * scale).round().max(1.0) as u32;
                    }
                    let source = std::slice::from_raw_parts(data, stride * self.height as usize);
                    let rgba = resample_bgra(source, stride, self.stride < 0, self.width, self.height, w, h);
                    Ok(Some(Frame {
                        width: w,
                        height: h,
                        rgba,
                    }))
                };
                unlock(buffer.0);
                return result;
            }
        }
        Err("Video did not provide a frame".into())
    }
}
// Center-aligned, filtered RGB conversion. The common 4K -> 1080p path averages
// four source pixels per output pixel instead of discarding three of them.
fn resample_bgra(src: &[u8], stride: usize, flip: bool, sw: u32, sh: u32, w: u32, h: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; w as usize * h as usize * 4];
    let row = |y: usize| { let n = if flip { sh as usize - 1 - y } else { y }; &src[n*stride..n*stride+sw as usize*4] };
    if sw == w && sh == h {
        for (y, dst) in rgba.chunks_exact_mut(w as usize * 4).enumerate() {
            for (p, q) in row(y).chunks_exact(4).zip(dst.chunks_exact_mut(4)) { q.copy_from_slice(&[p[2],p[1],p[0],255]); }
        }
        return rgba;
    }
    if sw == w * 2 && sh == h * 2 {
        for (y, dst) in rgba.chunks_exact_mut(w as usize * 4).enumerate() {
            let a = row(y * 2);
            let b = row(y * 2 + 1);
            for ((p, r), q) in a.chunks_exact(8).zip(b.chunks_exact(8)).zip(dst.chunks_exact_mut(4)) {
                for (k,c) in [2usize,1,0].into_iter().enumerate() {
                    q[k] = ((p[c] as u16 + p[c+4] as u16 + r[c] as u16 + r[c+4] as u16 + 2) / 4) as u8;
                }
                q[3] = 255;
            }
        }
        return rgba;
    }
    let axis = |out: u32, input: u32| -> Vec<(usize, usize, u32)> {
        (0..out).map(|i| {
            let coord = (((i as f64 + 0.5) * input as f64 / out as f64) - 0.5).clamp(0.0, input.saturating_sub(1) as f64);
            let lo = coord.floor() as usize;
            (lo, (lo+1).min(input as usize-1), ((coord-lo as f64)*256.0).round() as u32)
        }).collect()
    };
    let xs = axis(w,sw); let ys = axis(h,sh);
    for (dst, &(y0,y1,fy)) in rgba.chunks_exact_mut(w as usize*4).zip(ys.iter()) {
        let a=row(y0); let b=row(y1);
        for (q, &(x0,x1,fx)) in dst.chunks_exact_mut(4).zip(xs.iter()) {
            let i=x0*4; let j=x1*4;
            for (k,c) in [2usize,1,0].into_iter().enumerate() {
                let top = a[i+c] as u32*(256-fx)+a[j+c] as u32*fx;
                let bottom = b[i+c] as u32*(256-fx)+b[j+c] as u32*fx;
                q[k]=((top*(256-fy)+bottom*fy+32768)>>16) as u8;
            }
            q[3]=255;
        }
    }
    rgba
}

#[cfg(test)]
mod resize_tests {
    use super::*;
    #[test]
    fn bilinear_downscale_preserves_average() {
        let src=[0,0,0,255,255,255,255,255,255,255,255,255,0,0,0,255];
        assert_eq!(resample_bgra(&src,8,false,2,2,1,1),[128,128,128,255]);
    }
}
#[derive(Clone)]
pub struct Packet {
    pub frame: Arc<Frame>,
    pub fps: f64,
    pub version: u64,
}
#[derive(Default)]
struct Slot {
    latest: Option<Packet>,
    error: Option<String>,
}
struct StreamState {
    slot: Mutex<Slot>,
    ready: Condvar,
    stop: AtomicBool,
    pause: AtomicBool,
    fps: AtomicU32,
    quality: AtomicU32,
}
pub struct VideoStream {
    state: Arc<StreamState>,
    seen: Cell<u64>,
}
/// Read-only tap of the desktop producer. A preview never controls its
/// pause state or keeps an inactive desktop decoder alive.
#[derive(Clone)]
pub struct VideoFeed(Weak<StreamState>);
impl VideoFeed {
    pub fn alive(&self)->bool {
        self.0.upgrade().is_some_and(|s|!s.stop.load(Ordering::Relaxed))
    }
    pub fn latest(&self,seen:&mut u64)->Option<Packet>{
        let state=self.0.upgrade()?;
        if state.stop.load(Ordering::Relaxed){return None;}
        let slot=state.slot.lock().ok()?;
        let packet=slot.latest.as_ref()?;
        if packet.version==*seen{return None;}
        *seen=packet.version;
        Some(packet.clone())
    }
}
impl VideoStream {
    pub fn feed(&self)->VideoFeed {VideoFeed(Arc::downgrade(&self.state))}
    pub fn spawn(path: PathBuf, fps: u32, quality: u32) -> Self {
        Self::spawn_scaled(path, None, fps, quality)
    }
    pub fn preview(path: PathBuf, fps: u32, quality: u32, max:u32) -> Self {
        Self::spawn_scaled(path, Some(max), fps.clamp(1, 30), quality.min(720))
    }
    fn spawn_scaled(path: PathBuf, max_size: Option<u32>, fps: u32, quality: u32) -> Self {
        let state = Arc::new(StreamState {
            slot: Mutex::new(Slot::default()),
            ready: Condvar::new(),
            stop: AtomicBool::new(false),
            pause: AtomicBool::new(false),
            fps: AtomicU32::new(fps),
            quality: AtomicU32::new(quality),
        });
        let st = state.clone();
        thread::spawn(move || {
            win::lower_thread_priority();
            let mut version = 0;
            loop {
            if st.stop.load(Ordering::Relaxed) { break; }
            if st.pause.load(Ordering::Relaxed) && version != 0 {
                let Ok(guard)=st.slot.lock() else { break; };
                let Ok(guard)=st.ready.wait_while(guard, |_| st.pause.load(Ordering::Relaxed) && !st.stop.load(Ordering::Relaxed)) else { break; };
                drop(guard);
                if st.stop.load(Ordering::Relaxed) { break; }
            }
            let run = (|| -> Result<(), String> {
                let mut decoder = Decoder::open(&path)?;
                let fps = decoder.fps;
                let interval = Duration::from_secs_f64(1.0 / fps);
                let mut due = Instant::now();
                let mut credit = 0.0;
                let mut previous_config = None;
                while !st.stop.load(Ordering::Relaxed) {
                    if st.pause.load(Ordering::Relaxed) {
                        let guard = st.slot.lock().map_err(|_| "Video stream lock poisoned")?;
                        drop(st.ready.wait_while(guard, |_| st.pause.load(Ordering::Relaxed) && !st.stop.load(Ordering::Relaxed)).map_err(|_| "Video stream lock poisoned")?);
                        due = Instant::now();
                        continue;
                    }
                    let cap = st.fps.load(Ordering::Relaxed).clamp(1, 400) as f64;
                    let quality = st.quality.load(Ordering::Relaxed);
                    let changed = previous_config != Some((cap as u32, quality));
                    if changed { credit = 0.0; }
                    credit += cap.min(fps) / fps;
                    let output = version == 0 || changed || credit >= 1.0;
                    if output { credit = (credit - 1.0).max(0.0); }
                    if let Some(frame) = decoder.read_frame(output, Some(quality), max_size)? {
                        if changed && max_size.is_none() {
                            win::log(&format!("Wallpaper output {}x{}; source {:.2} FPS; cap {:.0} FPS",frame.width,frame.height,fps,cap));
                        }
                        previous_config = Some((cap as u32, quality));
                        version += 1;
                        let mut slot = st.slot.lock().map_err(|_| "Video stream lock poisoned")?;
                        slot.latest = Some(Packet {
                            frame: Arc::new(frame),
                            fps,
                            version,
                        });
                        st.ready.notify_all();
                    }
                    due += interval;
                    let now = Instant::now();
                    if now.saturating_duration_since(due) > interval * 2 {
                        due = now;
                    }
                    if due > now {
                        thread::sleep(due - now);
                    }
                }
                Ok(())
            })();
            if let Err(e) = run {
                win::log(&format!("Video decode failed: {e}"));
                if version == 0 {
                    if let Ok(mut slot) = st.slot.lock() {
                        slot.error = Some(e);
                        st.ready.notify_all();
                    }
                    break;
                }
                // Preserve the last decoded frame, reopen the source after a
                // transient decoder failure, and keep the frame sequence monotonic.
                if let Ok(guard)=st.slot.lock() {
                    let _wait=st.ready.wait_timeout_while(guard,Duration::from_secs(2),|_| !st.stop.load(Ordering::Relaxed));
                } else { break; }
            } else { break; }
            }
        });
        Self {
            state,
            seen: Cell::new(0),
        }
    }
    pub fn first(&self) -> Result<Packet, String> {
        let slot = self
            .state
            .slot
            .lock()
            .map_err(|_| "Video stream lock poisoned")?;
        let (slot, _) = self
            .state
            .ready
            .wait_timeout_while(slot, Duration::from_secs(8), |s| {
                s.latest.is_none() && s.error.is_none()
            })
            .map_err(|_| "Video stream lock poisoned")?;
        if let Some(e) = &slot.error {
            return Err(e.clone());
        }
        slot.latest
            .clone()
            .ok_or_else(|| "Video decoder did not respond in eight seconds".into())
    }
    /// Multiple displays can consume the same immutable frame independently.
    pub fn read_after(&self, seen: &mut u64) -> Result<Option<Packet>, String> {
        let slot = self
            .state
            .slot
            .lock()
            .map_err(|_| "Video stream lock poisoned")?;
        if let Some(e) = &slot.error {
            return Err(e.clone());
        }
        if let Some(p) = &slot.latest {
            if p.version != *seen {
                *seen = p.version;
                return Ok(Some(p.clone()));
            }
        }
        Ok(None)
    }
    pub fn latest(&self) -> Result<Option<Packet>, String> {
        let mut seen = self.seen.get();
        let p = self.read_after(&mut seen)?;
        self.seen.set(seen);
        Ok(p)
    }
    pub fn pause(&self, p: bool) {
        if self.state.pause.load(Ordering::Relaxed) == p { return; }
        if let Ok(_guard) = self.state.slot.lock() {
            self.state.pause.store(p, Ordering::Relaxed);
            self.state.ready.notify_all();
        }
    }
    pub fn configure(&self, fps: u32, quality: u32) {
        self.state.fps.store(fps, Ordering::Relaxed);
        self.state.quality.store(quality, Ordering::Relaxed);
    }
}
impl Drop for VideoStream {
    fn drop(&mut self) {
        if let Ok(_guard) = self.state.slot.lock() {
            self.state.stop.store(true, Ordering::Relaxed);
            self.state.ready.notify_all();
        }
    }
}
pub fn thumbnail(path: &Path) -> Result<Frame, String> {
    Decoder::open(path)?.read_frame(true,None,Some(320))?.ok_or_else(||"No thumbnail frame".into())
}

/// Exercise the same producer used by imported and Explore wallpapers without
/// changing the user's desktop or decoding audio.
pub fn playback_test(path: &Path) -> Result<(), String> {
    let decoder = Decoder::open(path)?;
    let native = (decoder.width, decoder.height);
    let source_fps = decoder.fps;
    drop(decoder);
    let stream = VideoStream::spawn(path.to_owned(), 5, 480);
    let first = stream.first()?;
    let mut seen = first.version;
    for (cap, quality) in [(5u32, 480u32), (15, 1080)] {
        stream.configure(cap, quality);
        let expected = fit_quality(native.0, native.1, quality);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(packet) = stream.read_after(&mut seen)? {
                if (packet.frame.width, packet.frame.height) == expected { break; }
            }
            if Instant::now() >= deadline { return Err(format!("Playback test: expected {}x{}", expected.0, expected.1)); }
            thread::sleep(Duration::from_millis(5));
        }
        let baseline = seen;
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(2) {
            if let Some(packet) = stream.read_after(&mut seen)? {
                if (packet.frame.width, packet.frame.height) != expected { return Err("Playback test: unexpected frame size".into()); }
            }
            thread::sleep(Duration::from_millis(5));
        }
        let rate = (seen - baseline) as f64 / started.elapsed().as_secs_f64();
        win::log(&format!("Playback test: cap {cap}, source {source_fps:.2}, actual {rate:.2} FPS, {}x{}", expected.0, expected.1));
        if rate > (cap as f64).min(source_fps) + 1.5 || rate < 0.5 {
            return Err("Playback test: unexpected frame rate".into());
        }
    }
    Ok(())
}

/// Optional audio playback uses the system media device. Native frame decoding always works independently.
pub struct Audio {
    alias: String,
}
fn mci(command: &str) -> Result<(), String> {
    let code = unsafe { mciSendStringW(wide(command).as_ptr(), null_mut(), 0, 0) };
    if code == 0 {
        Ok(())
    } else {
        Err(format!("Media audio device error {code}"))
    }
}
impl Audio {
    pub fn open(path: &Path) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let alias = format!("stillwave{}", NEXT.fetch_add(1, Ordering::Relaxed));
        mci(&format!(
            "open \"{}\" type mpegvideo alias {alias}",
            path.display()
        ))?;
        let a = Self { alias };
        let _ = mci(&format!("window {} state hide", a.alias));
        let _ = mci(&format!("setaudio {} volume to 1000", a.alias));
        if mci(&format!("play {} repeat", a.alias)).is_err() {
            mci(&format!("play {}", a.alias))?;
        }
        Ok(a)
    }
    pub fn pause(&self, p: bool) {
        let _ = mci(&format!(
            "{} {}",
            if p { "pause" } else { "resume" },
            self.alias
        ));
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        let _ = mci(&format!("close {}", self.alias));
    }
}
