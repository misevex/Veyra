#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![cfg(windows)]
mod engine;
mod catalog;
mod media;
mod model;
mod ui;
mod win;
mod update;

fn main() -> eframe::Result<()> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.get(1).map(|a| a == "--playback-test").unwrap_or(false) {
        let result = args.get(2).ok_or_else(|| "Missing local video path".to_owned())
            .and_then(|path| media::playback_test(std::path::Path::new(path)));
        match result {
            Ok(()) => win::log("Playback test passed"),
            Err(e) => { win::log(&e); std::process::exit(1); }
        }
        return Ok(());
    }
    if args.get(1).map(|a| a == "--video-test").unwrap_or(false) {
        if let Some(path) = args.get(2) {
            match media::Decoder::open(std::path::Path::new(path)).and_then(|mut d| d.next_frame())
            {
                Ok(frame) => {
                    win::log(&format!(
                        "Video self-test {}x{} passed",
                        frame.width, frame.height
                    ));
                }
                Err(e) => {
                    win::log(&e);
                    std::process::exit(1)
                }
            }
        }
        return Ok(());
    }
    let preview_welcome = args.iter().any(|arg| arg.to_string_lossy() == "--welcome-preview")
        || std::env::current_exe().ok().is_some_and(|path| path.to_string_lossy().to_ascii_lowercase().ends_with("\\veyra-setup-preview.exe"))
        || option_env!("VEYRA_WELCOME_PREVIEW") == Some("1")
        || option_env!("VEYRA_DOC_SCREENSHOTS").is_some();
    let _instance = if preview_welcome { None } else { match win::Instance::acquire() {
        Ok(i) => Some(i),
        Err(e) => {
            win::log(&e);
            win::alert(&e);
            return Ok(());
        }
    }};
    let icon = image::load_from_memory(include_bytes!("../assets/Veyra-Mono.png"))
        .ok()
        .map(|i| {
            let i = i.to_rgba8();
            eframe::egui::IconData {
                width: i.width(),
                height: i.height(),
                rgba: i.into_raw(),
            }
        });
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([1220.0, 810.0])
        .with_min_inner_size([960.0, 650.0])
        .with_decorations(false)
        .with_title("Veyra");
    if let Some(i) = icon {
        viewport = viewport.with_icon(i);
    }
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Veyra",
        options,
        Box::new(move |cc| Ok(Box::new(ui::Stillwave::new(cc, preview_welcome)))),
    )
}
