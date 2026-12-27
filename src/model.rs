use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum Wallpaper {
    Builtin(String),
    File(PathBuf),
}
impl Wallpaper {
    pub fn name(&self) -> String {
        match self {
            Self::Builtin(n) => n.clone(),
            Self::File(path) => path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        }
    }
    pub fn key(&self) -> String {
        match self {
            Self::Builtin(n) => format!("builtin:{n}"),
            Self::File(p) => p.to_string_lossy().into_owned(),
        }
    }
    pub fn is_video(&self) -> bool {
        match self {
            Self::File(p) => matches!(
                p.extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .as_str(),
                "mp4" | "m4v" | "mov" | "avi" | "wmv" | "mkv"
            ),
            _ => false,
        }
    }
    pub fn is_live(&self) -> bool {
        matches!(self, Self::Builtin(_)) || self.is_video()
    }
    pub fn kind(&self) -> &'static str {
        if self.is_video() {
            "VIDEO"
        } else if self.is_live() {
            "LIVE"
        } else {
            "IMAGE"
        }
    }
}
pub const QUALITIES: [(u32, &str); 5] = [(480, "480p"), (720, "720p"), (1080, "1080p"), (1440, "1440p"), (2160, "4K")];
pub fn quality_limit(v: u32) -> u32 {
    QUALITIES.iter().find(|(q, _)| *q == v).map(|(q, _)| *q).unwrap_or(720)
}
/// Preserve the source aspect ratio and never enlarge it.
pub fn fit_quality(w: u32, h: u32, quality: u32) -> (u32, u32) {
    let short = quality_limit(quality);
    let long = short * 16 / 9;
    let (mw, mh) = if w >= h { (long, short) } else { (short, long) };
    let scale = (mw as f64 / w.max(1) as f64).min(mh as f64 / h.max(1) as f64).min(1.0);
    ((w as f64 * scale).round().max(1.0) as u32, (h as f64 * scale).round().max(1.0) as u32)
}
#[derive(Clone, Debug)]
pub struct Settings {
    pub light: bool,
    pub muted: bool,
    pub paused: bool,
    pub fps: u32,
    pub quality: u32,
    pub game_mode: bool,
    pub onboarding_complete: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            light: false,
            muted: true,
            paused: false,
            fps: 30,
            quality: 720,
            game_mode: false,
            onboarding_complete: false,
        }
    }
}
// Keep the pre-rename data directory so Veyra loads existing wallpapers and preferences.
pub fn data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Stillwave")
}
pub fn load_settings(dir: &Path) -> Settings {
    let mut s = Settings::default();
    if let Ok(text) = fs::read_to_string(dir.join("settings.txt")) {
        // Existing installations without the new key are already set up.
        s.onboarding_complete = text.lines().any(|line| matches!(line.split_once('=').map(|(key, _)| key), Some("quality" | "fps" | "light" | "game_mode")));
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let b = v.eq_ignore_ascii_case("true");
                match k {
                    "light" => s.light = b,
                    "muted" => s.muted = b,
                    "paused" => s.paused = b,
                    "fps" => if let Ok(n) = v.parse::<u32>() { s.fps = n.clamp(1, 400); },
                    "quality" => if let Ok(n) = v.parse::<u32>() { s.quality = quality_limit(n); },
                    "game_mode" => s.game_mode = b,
                    "onboarding_complete" => s.onboarding_complete = b,
                    _ => {}
                }
            }
        }
    }
    s
}
pub fn save_settings(dir: &Path, s: &Settings) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    fs::write(
        dir.join("settings.txt"),
        format!(
            "muted={}\npaused={}\nlight={}\nfps={}\nquality={}\ngame_mode={}\nonboarding_complete={}\n",
            s.muted, s.paused, s.light, s.fps, s.quality, s.game_mode, s.onboarding_complete
        ),
    )
}
pub fn load_library(dir: &Path) -> Vec<Wallpaper> {
    let mut a = vec![
        Wallpaper::Builtin("Tide".into()),
        Wallpaper::Builtin("Nocturne".into()),
        Wallpaper::Builtin("Ember".into()),
    ];
    if let Ok(text) = fs::read_to_string(dir.join("library.txt")) {
        for line in text.lines() {
            if let Some(name) = line.strip_prefix("!hidden-builtin:") {
                a.retain(|item| !matches!(item, Wallpaper::Builtin(n) if n == name));
                continue;
            }
            let p = PathBuf::from(line);
            let w = Wallpaper::File(p.clone());
            if p.is_file() && !a.contains(&w) {
                a.push(w)
            }
        }
    }
    a
}
pub fn save_library(dir: &Path, library: &[Wallpaper]) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut s = String::new();
    for name in ["Tide", "Nocturne", "Ember"] {
        if !library.iter().any(|item| matches!(item, Wallpaper::Builtin(n) if n == name)) {
            s.push_str("!hidden-builtin:");
            s.push_str(name);
            s.push('\n');
        }
    }
    for item in library {
        if let Wallpaper::File(p) = item {
            s.push_str(&p.to_string_lossy());
            s.push('\n')
        }
    }
    fs::write(dir.join("library.txt"), s)
}
pub fn import_files(dir: &Path, files: Vec<PathBuf>) -> Result<Vec<Wallpaper>, String> {
    let folder = dir.join("Wallpapers");
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    for source in files {
        let name = source.file_name().ok_or("Missing filename")?;
        let mut dest = folder.join(name);
        if source != dest {
            let stem = source.file_stem().unwrap_or_default().to_string_lossy();
            let ext = source.extension().unwrap_or_default().to_string_lossy();
            let mut i = 1;
            while dest.exists() {
                dest = folder.join(format!("{stem}-{i}.{ext}"));
                i += 1;
            }
            fs::copy(&source, &dest).map_err(|e| format!("{}: {e}", source.display()))?;
        }
        result.push(Wallpaper::File(dest));
    }
    Ok(result)
}

#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
impl Frame {
    pub fn from_image(image: image::DynamicImage) -> Self {
        let i = image.to_rgba8();
        Self {
            width: i.width(),
            height: i.height(),
            rgba: i.into_raw(),
        }
    }
    pub fn save_png(&self, path: &Path) -> Result<(), String> {
        image::save_buffer(
            path,
            &self.rgba,
            self.width,
            self.height,
            image::ColorType::Rgba8,
        )
        .map_err(|e| e.to_string())
    }
    /// Convert to a Windows-compatible opaque 24-bit BMP, including WebP and transparent PNG input.
    pub fn save_wallpaper_bmp(&self, path: &Path) -> Result<(), String> {
        if self.width == 0
            || self.height == 0
            || self.rgba.len() != self.width as usize * self.height as usize * 4
        {
            return Err("Invalid wallpaper pixels".into());
        }
        let rgb: Vec<u8> = self
            .rgba
            .chunks_exact(4)
            .flat_map(|p| {
                let a = p[3] as u16;
                [
                    (p[0] as u16 * a / 255) as u8,
                    (p[1] as u16 * a / 255) as u8,
                    (p[2] as u16 * a / 255) as u8,
                ]
            })
            .collect();
        image::save_buffer_with_format(
            path,
            &rgb,
            self.width,
            self.height,
            image::ColorType::Rgb8,
            image::ImageFormat::Bmp,
        )
        .map_err(|e| e.to_string())
    }
    pub fn thumbnail(&self, max: u32) -> Self {
        let src = image::ImageBuffer::<image::Rgba<u8>,_>::from_raw(self.width, self.height, self.rgba.as_slice())
            .expect("valid RGBA frame");
        let scale=(max as f64/self.width.max(self.height).max(1) as f64).min(1.0);
        let w=(self.width as f64*scale).round().max(1.0) as u32;
        let h=(self.height as f64*scale).round().max(1.0) as u32;
        let out=image::imageops::thumbnail(&src,w,h);
        Self{width:w,height:h,rgba:out.into_raw()}
    }
    /// Scale only the small preview, directly from a borrowed desktop frame.
    pub fn preview_sample(&self,max:u32)->Self {
        if self.width.max(self.height)<=max{return self.clone();}
        let scale=max as f64/self.width.max(self.height) as f64;
        let w=(self.width as f64*scale).round().max(1.0) as u32;
        let h=(self.height as f64*scale).round().max(1.0) as u32;
        let axis=|n:u32,src:u32|->Vec<(usize,usize,u32)>{
            (0..n).map(|i|{
                let p=(((i as f64+0.5)*src as f64/n as f64)-0.5).clamp(0.0,src.saturating_sub(1) as f64);
                let a=p.floor() as usize;(a,(a+1).min(src as usize-1),((p-a as f64)*256.0).round() as u32)
            }).collect()
        };
        let xs=axis(w,self.width);let ys=axis(h,self.height);
        let mut rgba=vec![0;w as usize*h as usize*4];
        let stride=self.width as usize*4;
        for (row,&(y0,y1,fy)) in rgba.chunks_exact_mut(w as usize*4).zip(ys.iter()){
            for (p,&(x0,x1,fx)) in row.chunks_exact_mut(4).zip(xs.iter()){
                for c in 0..3 {
                    let a=self.rgba[y0*stride+x0*4+c] as u32*(256-fx)+self.rgba[y0*stride+x1*4+c] as u32*fx;
                    let b=self.rgba[y1*stride+x0*4+c] as u32*(256-fx)+self.rgba[y1*stride+x1*4+c] as u32*fx;
                    p[c]=((a*(256-fy)+b*fy+32768)>>16) as u8;
                }
                p[3]=255;
            }
        }
        Self{width:w,height:h,rgba}
    }
}
pub fn scene(name: &str, w: u32, h: u32, time: f32) -> Frame {
    let (base, a, b): ([f32; 3], [f32; 3], [f32; 3]) = match name {
        "Ember" => (
            [27.0, 10.0, 22.0],
            [182.0, 76.0, 56.0],
            [228.0, 156.0, 96.0],
        ),
        "Nocturne" => (
            [9.0, 11.0, 32.0],
            [57.0, 68.0, 162.0],
            [142.0, 118.0, 205.0],
        ),
        _ => (
            [5.0, 20.0, 27.0],
            [19.0, 122.0, 120.0],
            [90.0, 212.0, 195.0],
        ),
    };
    let mut pixels = vec![0; w as usize * h as usize * 4];
    let centers: Vec<_> = (0..4)
        .map(|i| {
            let i = i as f32;
            (
                0.5 + 0.32 * (time * (0.7 + i * 0.15) + i * 1.6).sin(),
                0.5 + 0.35 * (time * (0.5 + i * 0.12) + i * 1.1).cos(),
            )
        })
        .collect();
    for y in 0..h {
        let fy = y as f32 / h as f32;
        for x in 0..w {
            let fx = x as f32 / w as f32;
            let mut c = base;
            for (i, (cx, cy)) in centers.iter().enumerate() {
                let dx = (fx - cx) / 0.55;
                let dy = (fy - cy) / 0.72;
                let fade = (1.0 - dx * dx - dy * dy).max(0.0);
                let alpha = fade * fade * if i % 2 == 0 { 0.39 } else { 0.24 };
                let color = if i % 2 == 0 { a } else { b };
                for k in 0..3 {
                    c[k] = c[k] * (1.0 - alpha) + color[k] * alpha;
                }
            }
            let p = ((y * w + x) * 4) as usize;
            pixels[p..p + 4].copy_from_slice(&[c[0] as u8, c[1] as u8, c[2] as u8, 255]);
        }
    }
    for i in 0..32 {
        let f = i as f32;
        let x = ((0.5 + 0.47 * (f * 12.98).sin() + 0.015 * (time + f).sin()) * w as f32) as u32;
        let y = ((0.5 + 0.47 * (f * 7.31).cos()) * h as f32) as u32;
        if x < w && y < h {
            let p = ((y * w + x) * 4) as usize;
            let alpha = 0.12 + 0.08 * (time + f).sin();
            for k in 0..3 {
                pixels[p + k] = (pixels[p + k] as f32 * (1.0 - alpha) + 220.0 * alpha) as u8;
            }
        }
    }
    Frame {
        width: w,
        height: h,
        rgba: pixels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quality_fits_source_and_orientation() {
        assert_eq!(fit_quality(7680, 4320, 2160), (3840, 2160));
        assert_eq!(fit_quality(1080, 1920, 720), (720, 1280));
        assert_eq!(fit_quality(640, 360, 2160), (640, 360));
    }
    #[test]
    fn generated_frame_has_opaque_pixels_and_motion() {
        let a = scene("Tide", 64, 36, 0.0);
        let b = scene("Tide", 64, 36, 2.0);
        assert_eq!(a.rgba.len(), 64 * 36 * 4);
        assert!(a.rgba.chunks_exact(4).all(|p| p[3] == 255));
        assert_ne!(a.rgba, b.rgba);
    }
    #[test]
    fn existing_settings_format_round_trip() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("stillwave-rust-test-{stamp}"));
        let expected = Settings {
            light: true,
            muted: false,
            paused: true,
            fps: 400,
            quality: 2160,
            game_mode: true,
            onboarding_complete: true,
        };
        save_settings(&dir, &expected).unwrap();
        let path = dir.join("settings.txt");
        let saved = fs::read_to_string(&path).unwrap();
        assert!(!saved.lines().any(|line| line.starts_with("tray=")));
        fs::write(&path, format!("{saved}tray=false\n")).unwrap();
        let actual = load_settings(&dir);
        assert_eq!(actual.light, expected.light);
        assert_eq!(actual.muted, expected.muted);
        assert_eq!(actual.paused, expected.paused);
        assert_eq!(actual.fps, expected.fps);
        assert_eq!(actual.quality, expected.quality);
        assert_eq!(actual.game_mode, expected.game_mode);
        assert!(actual.onboarding_complete);
        let _ = fs::remove_file(dir.join("settings.txt"));
        let _ = fs::remove_dir(dir);
    }
}
