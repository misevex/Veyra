//! Independent desktop render worker. Live wallpapers never overwrite the Windows still background.
use crate::{
    media::{Audio, VideoStream, VideoFeed},
    model::{fit_quality, quality_limit, scene, Frame, Wallpaper},
    win::{self, Monitor, StaticWallpapers, Surface},
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
pub enum Command {
    Apply {
        monitors: Vec<Monitor>,
        wallpaper: Wallpaper,
        muted: bool,
        paused: bool,
        fps: u32,
        quality: u32,
    },
    Configure { fps: u32, quality: u32 },
    Mute(bool),
    Pause(bool),
    Restore,
    Shutdown,
}
pub enum Event {
    Applied {
        monitor: String,
        wallpaper: Wallpaper,
        message: String,
    },
    Failed {
        monitor: String,
        message: String,
    },
    Status(String),
    Done,
    Restored(String),
}
type Wake = Arc<dyn Fn() + Send + Sync>;
pub struct Engine {
    tx: Sender<Command>,
    pub events: Receiver<Event>,
    thread: Option<JoinHandle<()>>,
    finished: Arc<AtomicBool>,
    feeds: Arc<Mutex<HashMap<PathBuf,VideoFeed>>>,
}
impl Engine {
    pub fn start(dir: PathBuf, wake: Wake) -> Self {
        let (tx, rx) = mpsc::channel();
        let (event_tx, events) = mpsc::channel();
        let feeds=Arc::new(Mutex::new(HashMap::new()));
        let worker_feeds=feeds.clone();
        let finished=Arc::new(AtomicBool::new(false));
        let worker_finished=finished.clone();
        let thread = thread::Builder::new()
            .name("Stillwave desktop renderer".into())
            .spawn(move || {run(dir, rx, event_tx, wake,worker_feeds);worker_finished.store(true,Ordering::Release);})
            .expect("create desktop worker");
        Self {
            tx,
            events,
            thread: Some(thread),
            finished,
            feeds,
        }
    }
    pub fn preview_feed(&self,path:&Path)->Option<VideoFeed>{
        self.feeds.lock().ok()?.get(path).filter(|v|v.alive()).cloned()
    }
    pub fn send(&self, c: Command) -> bool {
        self.tx.send(c).is_ok()
    }
    pub fn control(&self)->(Sender<Command>,Arc<AtomicBool>) {(self.tx.clone(),self.finished.clone())}
}
impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
struct Notifier {
    tx: Sender<Event>,
    wake: Wake,
}
impl Notifier {
    fn send(&self, e: Event) {
        let _ = self.tx.send(e);
        (self.wake)();
    }
    fn status(&self, s: impl Into<String>) {
        let s = s.into();
        win::log(&s);
        self.send(Event::Status(s));
    }
}
struct SharedVideo {
    path: PathBuf,
    stream: VideoStream,
    audio: RefCell<Option<Audio>>,
    muted: Cell<bool>,
    paused: Cell<bool>,
}
impl SharedVideo {
    fn new(path: PathBuf, fps: u32, quality: u32) -> Self {
        Self {
            stream: VideoStream::spawn(path.clone(), fps, quality),
            path,
            audio: RefCell::new(None),
            muted: Cell::new(true),
            paused: Cell::new(false),
        }
    }
    fn mute(&self, value: bool) {
        if self.muted.replace(value) == value {
            return;
        }
        let mut audio = self.audio.borrow_mut();
        if value {
            *audio = None;
        } else {
            match Audio::open(&self.path) {
                Ok(a) => {
                    a.pause(self.paused.get());
                    *audio = Some(a)
                }
                Err(e) => win::log(&format!("Optional audio unavailable: {e}")),
            }
        }
    }
    fn pause(&self, value: bool) {
        if self.paused.replace(value) == value {
            return;
        }
        self.stream.pause(value);
        if let Some(a) = self.audio.borrow().as_ref() {
            a.pause(value)
        }
    }
}
type VideoPool = HashMap<PathBuf, Weak<SharedVideo>>;
fn get_video(pool: &mut VideoPool, path: &Path, fps: u32, quality: u32) -> Rc<SharedVideo> {
    if let Some(shared) = pool.get(path).and_then(Weak::upgrade) {
        win::log("Reusing shared Rust video decoder");
        return shared;
    }
    let video = Rc::new(SharedVideo::new(path.to_path_buf(), fps, quality));
    pool.insert(path.to_path_buf(), Rc::downgrade(&video));
    video
}
enum Source {
    Scene { name: String, time: f32 },
    Video { shared: Rc<SharedVideo>, seen: u64 },
}
struct Live {
    monitor: Monitor,
    wallpaper: Wallpaper,
    surface: Surface,
    source: Source,
    base: Frame,
    last: Arc<Frame>,
    paused: bool,
    interval: Duration,
    quality: u32,
    last_draw: Instant,
    last_check: Instant,
    last_probe: Instant,
    last_recovery: Instant,
    verified: bool,
    failed_probes: u8,
    attempt: u8,
    frames: u32,
    total_ms: f64,
}
impl Live {
    fn recover_surface(&mut self, now:Instant, reason:&str, alternate:bool) {
        // Keep the existing composited frame alive until a replacement is ready.
        // Explorer can be unavailable for several seconds during a desktop reset.
        if now.duration_since(self.last_recovery)<Duration::from_secs(3) {return;}
        self.last_recovery=now;
        let next=if alternate {(self.attempt+1)%3}else{self.attempt};
        let result=(||->Result<Surface,String>{
            let mut s=if next==0 {Surface::new(self.monitor.bounds)?}else{Surface::alternate(self.monitor.bounds,next)?};
            s.present(&self.last)?;
            s.show()?;
            Ok(s)
        })();
        match result {
            Ok(surface)=>{
                self.surface=surface;
                self.attempt=next;
                self.verified=false;
                self.failed_probes=0;
                win::log(&format!("Desktop layer recovered on {}: {reason}",self.monitor.id));
            }
            Err(e)=>{
                // Retry another safe slot later; never deliberately remove a
                // working/partially working renderer because of a probe failure.
                self.attempt=(next+1)%3;
                win::log(&format!("Desktop layer retry on {}: {e}; {reason}",self.monitor.id));
            }
        }
    }
    fn mute(&self, value: bool) {
        if let Source::Video { shared, .. } = &self.source {
            shared.mute(value)
        }
    }
    fn pause(&mut self, value: bool) {
        if self.paused == value { return; }
        self.paused = value;
        self.last_draw = Instant::now();
        if !value {self.verified=false;self.failed_probes=0;}
        if let Source::Video { shared, .. } = &self.source {
            shared.pause(value)
        }
    }
    fn configure(&mut self, fps: u32, quality: u32) {
        self.interval = Duration::from_secs_f64(1.0 / fps.clamp(1, 400) as f64);
        self.quality = quality_limit(quality);
        if let Source::Video { shared, .. } = &self.source {
            shared.stream.configure(fps, quality);
        }
    }
    fn tick(&mut self, notify: &Notifier) -> Result<(), String> {
        let now = Instant::now();
        if now.duration_since(self.last_check) >= Duration::from_secs(if self.paused {2}else{1}) {
            self.last_check = now;
            if let Err(e) = self.surface.maintain() {
                self.recover_surface(now,&e,false);
            }
        }
        // The video producer already caps output while preserving source speed.
        // Procedural scenes are timed here; render only the newest available video frame.
        if !self.paused && (matches!(&self.source, Source::Video { .. }) || now.duration_since(self.last_draw) >= self.interval) {
            let started = Instant::now();
            let elapsed = now.duration_since(self.last_draw).as_secs_f32();
            self.last_draw = now;
            let next = match &mut self.source {
                Source::Scene { name, time } => {
                    *time += elapsed * 0.55;
                    let (w, h) = scene_size(&self.monitor, self.quality);
                    Some(Arc::new(scene(name, w, h, *time)))
                }
                Source::Video { shared, seen } => shared.stream.read_after(seen)?.map(|p| p.frame),
            };
            if let Some(frame) = next {
                if let Err(e)=self.surface.present(&frame) {
                    self.recover_surface(now,&e,false);
                    return Ok(());
                }
                self.last=frame;
                self.frames += 1;
                self.total_ms += started.elapsed().as_secs_f64() * 1000.0;
                if self.frames % 120 == 0 {
                    let ms = self.total_ms / self.frames as f64;
                    win::log(&format!(
                        "Rust native frame average {ms:.1}ms on {}",
                        self.monitor.id
                    ));
                }
            }
        }
        if now.duration_since(self.last_probe) >= Duration::from_secs(if self.paused || self.verified {12} else {3}) {
            self.last_probe = now;
            if let Some((matched, total)) = self.surface.probe_against(if self.paused {None}else{Some(&self.base)}) {
                win::log(&format!(
                    "Composited screen probe {}: {matched}/{total}",
                    self.monitor.id
                ));
                if matched * 3 >= total * 2 {
                    self.failed_probes = 0;
                    if !self.verified {
                        self.verified = true;
                        let message = format!("{} wallpaper visible on {}.",if self.paused {"Paused"}else{"Live"},self.monitor.id);
                        win::log(&message);
                        notify.send(Event::Applied {
                            monitor: self.monitor.id.clone(),
                            wallpaper: self.wallpaper.clone(),
                            message,
                        });
                    }
                } else {
                    self.failed_probes = self.failed_probes.saturating_add(1);
                    // Re-submit the retained frame before trying another native layer.
                    // A missed screen sample alone must not tear down the wallpaper.
                    if let Err(e)=self.surface.present(&self.last).and_then(|_|self.surface.show()) {
                        self.recover_surface(now,&e,false);
                    }
                    if self.failed_probes >= 3 {
                        self.verified = false;
                        self.recover_surface(now,"Repeated compositor mismatch",true);
                    }
                }
            }
        }
        Ok(())
    }
}
fn scene_size(m: &Monitor, quality: u32) -> (u32, u32) {
    let w = m.bounds.width().max(1) as u32;
    let h = m.bounds.height().max(1) as u32;
    fit_quality(w, h, quality)
}
fn static_path(dir: &Path, m: &Monitor) -> PathBuf {
    let name: String = m.id.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    dir.join("Fallbacks")
        .join(format!("rust-{name}-{stamp}.bmp"))
}
fn apply(
    dir: &Path,
    m: Monitor,
    wallpaper: Wallpaper,
    muted: bool,
    paused: bool,
    fps: u32,
    quality: u32,
    live: &mut HashMap<String, Live>,
    statics: &mut StaticWallpapers,
    pool: &mut VideoPool,
) -> Result<String, String> {
    win::log(&format!(
        "Apply {} on {} {:?}; paused={paused}",
        wallpaper.name(),
        m.id,
        m.bounds
    ));
    if !wallpaper.is_live() {
        if let Wallpaper::File(path) = &wallpaper {
            let frame =
                Frame::from_image(image::open(path).map_err(|e| format!("Read wallpaper: {e}"))?);
            let bmp = static_path(dir, &m);
            fs::create_dir_all(bmp.parent().unwrap()).map_err(|e| e.to_string())?;
            frame.save_wallpaper_bmp(&bmp)?;
            statics.set(&m, &bmp)?;
            live.remove(&m.id);
            return Ok(format!(
                "{} applied through Windows wallpaper settings.",
                wallpaper.name()
            ));
        }
    }
    let (source, first) = match &wallpaper {
        Wallpaper::Builtin(name) => {
            let (w, h) = scene_size(&m, quality);
            (
                Source::Scene {
                    name: name.clone(),
                    time: 0.0,
                },
                Arc::new(scene(name, w, h, 0.0)),
            )
        }
        Wallpaper::File(path) => {
            let shared = get_video(pool, path, fps, quality);
            let p = shared.stream.first()?;
            (
                Source::Video {
                    shared,
                    seen: p.version,
                },
                p.frame,
            )
        }
    };
    let attach = |attempt: u8| -> Result<Surface, String> {
        let mut surface = if attempt == 0 {
            Surface::new(m.bounds)?
        } else {
            Surface::alternate(m.bounds, attempt)?
        };
        surface.present(&first)?;
        surface.show()?;
        Ok(surface)
    };
    let mut error = String::new();
    let mut attached = None;
    for attempt in 0..=2 {
        match attach(attempt) {
            Ok(s) => {
                attached = Some((s, attempt));
                break;
            }
            Err(e) => {
                win::log(&format!("Live renderer {attempt}: {e}"));
                error = e;
            }
        }
    }
    let (surface, attempt) = attached.ok_or(error)?;
    let mut entry = Live {
        monitor: m.clone(),
        wallpaper: wallpaper.clone(),
        surface,
        source,
        base: first.thumbnail(640),
        last: first,
        paused: false,
        interval: Duration::from_secs_f64(1.0 / fps.clamp(1, 400) as f64),
        quality,
        last_draw: Instant::now(),
        last_check: Instant::now(),
        last_probe: Instant::now(),
        last_recovery: Instant::now()-Duration::from_secs(3),
        verified: false,
        failed_probes: 0,
        attempt,
        frames: 0,
        total_ms: 0.0,
    };
    entry.pause(paused);
    entry.mute(muted);
    live.insert(m.id.clone(), entry);
    pool.retain(|_, v| v.strong_count() > 0);
    Ok(if paused {
        "Wallpaper paused. Resume playback in Settings.".into()
    } else {
        "Live playback started; checking desktop visibility.".into()
    })
}
fn run(dir: PathBuf, rx: Receiver<Command>, tx: Sender<Event>, wake: Wake, feeds:Arc<Mutex<HashMap<PathBuf,VideoFeed>>>) {
    let notify = Notifier { tx, wake };
    let _com = match win::Com::new(true) {
        Ok(c) => c,
        Err(e) => {
            notify.status(e);
            notify.send(Event::Done);
            return;
        }
    };
    win::lower_thread_priority();
    let mut live = HashMap::<String, Live>::new();
    let mut statics = StaticWallpapers::new();
    let mut pool = VideoPool::new();
    loop {
        win::pump_messages();
        let wait = live.values().filter(|l| !l.paused).map(|l| {
            if matches!(&l.source, Source::Video { .. }) {
                l.interval.min(Duration::from_millis(12))
            } else {
                l.interval.saturating_sub(l.last_draw.elapsed())
                    .min(Duration::from_millis(100))
            }
        }).min().unwrap_or(Duration::from_millis(500));
        match rx.recv_timeout(wait) {
            Ok(Command::Apply {
                monitors,
                wallpaper,
                muted,
                paused,
                fps,
                quality,
            }) => {
                for l in live.values_mut() {
                    l.pause(paused);
                    l.configure(fps, quality);
                }
                let mut errors = Vec::new();
                for m in monitors {
                    let id = m.id.clone();
                    match apply(
                        &dir,
                        m,
                        wallpaper.clone(),
                        muted,
                        paused,
                        fps,
                        quality,
                        &mut live,
                        &mut statics,
                        &mut pool,
                    ) {
                        Ok(message) => notify.send(Event::Applied {
                            monitor: id,
                            wallpaper: wallpaper.clone(),
                            message,
                        }),
                        Err(e) => errors.push(format!("{id}: {e}")),
                    }
                }
                if let Ok(mut slots)=feeds.lock() {
                    slots.clear();
                    for l in live.values() {
                        if let Source::Video{shared,..}=&l.source {slots.insert(shared.path.clone(),shared.stream.feed());}
                    }
                }
                if !errors.is_empty() {
                    notify.status(format!("Apply failed: {}", errors.join("; ")))
                }
                notify.send(Event::Done)
            }
            Ok(Command::Mute(v)) => {
                for l in live.values() {
                    l.mute(v)
                }
            }
            Ok(Command::Configure { fps, quality }) => {
                for l in live.values_mut() { l.configure(fps, quality); }
                win::log(&format!("Playback cap {fps} FPS; quality {quality}p"));
            }
            Ok(Command::Pause(v)) => {
                for l in live.values_mut() {
                    l.pause(v)
                }
            }
            Ok(Command::Restore) => {
                live.clear();
                pool.clear();
                if let Ok(mut slots)=feeds.lock(){slots.clear();}
                let message = match statics.restore() {
                    Ok(()) => "Original desktop restored.".into(),
                    Err(e) => format!("Desktop restore failed: {e}"),
                };
                notify.send(Event::Restored(message));
            }
            Ok(Command::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let mut failed = Vec::new();
        for (id, entry) in live.iter_mut() {
            if let Err(e) = entry.tick(&notify) {
                let message=format!("Live wallpaper failed on {id}: {e}. Windows still background was not modified.");
                win::log(&message);
                notify.send(Event::Failed {
                    monitor: id.clone(),
                    message,
                });
                failed.push(id.clone());
            }
        }
        for id in failed {
            live.remove(&id);
        }
    }
    live.clear();
    if let Err(e) = statics.restore() {
        win::log(&format!("Restore on exit failed: {e}"))
    }
}
