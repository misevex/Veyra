//! Narrow Win32/COM bindings. The wallpaper engine owns all native handles on its worker thread.
use crate::model::Frame;
use std::os::windows::ffi::OsStrExt;
use std::{
    collections::HashMap,
    ffi::c_void,
    fs::OpenOptions,
    io::Write,
    mem::{size_of, zeroed},
    path::Path,
    ptr::{null, null_mut},
    sync::{Mutex, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub type Hwnd = isize;
type Hdc = isize;
type Handle = isize;
type Hr = i32;
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl Rect {
    pub fn width(self) -> i32 {
        self.right - self.left
    }
    pub fn height(self) -> i32 {
        self.bottom - self.top
    }
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: i32,
    y: i32,
}
#[repr(C)]
struct PaintStruct {
    dc:Hdc,
    erase:i32,
    rect:Rect,
    restore:i32,
    update:i32,
    reserved:[u8;32],
}
#[repr(C)]
struct Size {
    cx: i32,
    cy: i32,
}
#[repr(C)]
struct Blend {
    op: u8,
    flags: u8,
    alpha: u8,
    format: u8,
}
#[repr(C)]
struct BitmapHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bits: u16,
    compression: u32,
    image_size: u32,
    x_pels: i32,
    y_pels: i32,
    used: u32,
    important: u32,
}
#[repr(C)]
struct BitmapInfo {
    header: BitmapHeader,
    colors: [u32; 1],
}
impl BitmapInfo {
    fn new(w: i32, h: i32) -> Self {
        Self {
            header: BitmapHeader {
                size: 40,
                width: w,
                height: -h,
                planes: 1,
                bits: 32,
                compression: 0,
                image_size: 0,
                x_pels: 0,
                y_pels: 0,
                used: 0,
                important: 0,
            },
            colors: [0],
        }
    }
}
#[repr(C)]
struct WindowClass {
    style: u32,
    proc: unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize,
    class_extra: i32,
    window_extra: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    brush: Handle,
    menu: *const u16,
    name: *const u16,
}
#[repr(C)]
struct MonitorInfo {
    size: u32,
    monitor: Rect,
    work: Rect,
    flags: u32,
    device: [u16; 32],
}
#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: Point,
    private: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Guid {
    pub a: u32,
    pub b: u16,
    pub c: u16,
    pub d: [u8; 8],
}
pub const fn guid(a: u32, b: u16, c: u16, d: [u8; 8]) -> Guid {
    Guid { a, b, c, d }
}
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
pub fn wide_path(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Tray commands have to wake the actual HWND, not only schedule an egui repaint.
/// The native renderer may suspend rendering entirely while its window is hidden.
pub fn wake_ui(hwnd:Hwnd,activate:bool,close:bool)->bool {
    unsafe {
        if hwnd==0 || IsWindow(hwnd)==0 {return false;}
        if IsIconic(hwnd)!=0 {ShowWindow(hwnd,9);} // SW_RESTORE
        else if IsWindowVisible(hwnd)==0 {ShowWindow(hwnd,if activate {5}else{4});}
        if activate {SetForegroundWindow(hwnd);}
        InvalidateRect(hwnd,null(),0);
        if close {PostMessageW(hwnd,0x0010,0,0);} // WM_CLOSE
        true
    }
}

pub unsafe fn slot<T: Copy>(p: *mut c_void, index: usize) -> T {
    let v = *(p as *const *const *const c_void);
    std::mem::transmute_copy(&*v.add(index))
}
pub unsafe fn release(p: *mut c_void) {
    if !p.is_null() {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 = slot(p, 2);
        f(p);
    }
}
pub fn check(hr: Hr, label: &str) -> Result<(), String> {
    if hr < 0 {
        Err(format!("{label}: HRESULT 0x{:08X}", hr as u32))
    } else {
        Ok(())
    }
}
pub fn error(label: &str) -> String {
    format!("{label}: {}", std::io::Error::last_os_error())
}

#[link(name = "user32")]
extern "system" {
    fn EnumDisplayMonitors(
        hdc: Hdc,
        clip: *const Rect,
        callback: unsafe extern "system" fn(Handle, Hdc, *mut Rect, isize) -> i32,
        lp: isize,
    ) -> i32;
    fn GetMonitorInfoW(monitor: Handle, info: *mut MonitorInfo) -> i32;
    fn FindWindowW(class: *const u16, title: *const u16) -> Hwnd;
    fn FindWindowExW(parent: Hwnd, after: Hwnd, class: *const u16, title: *const u16) -> Hwnd;
    fn EnumWindows(callback: unsafe extern "system" fn(Hwnd, isize) -> i32, lp: isize) -> i32;
    fn SendMessageTimeoutW(
        h: Hwnd,
        msg: u32,
        w: usize,
        l: isize,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> isize;
    fn GetWindowLongPtrW(h: Hwnd, index: i32) -> isize;
    fn SetWindowLongPtrW(h:Hwnd,index:i32,value:isize)->isize;
    fn GetWindow(h:Hwnd,command:u32)->Hwnd;
    fn GetWindowRect(h:Hwnd,rect:*mut Rect)->i32;
    fn BeginPaint(h:Hwnd,paint:*mut PaintStruct)->Hdc;
    fn EndPaint(h:Hwnd,paint:*const PaintStruct)->i32;
    fn GetParent(h: Hwnd) -> Hwnd;
    fn SetWindowPos(h: Hwnd, after: Hwnd, x: i32, y: i32, w: i32, hgt: i32, flags: u32) -> i32;
    fn ScreenToClient(h: Hwnd, p: *mut Point) -> i32;
    fn IsWindow(h: Hwnd) -> i32;
    fn IsWindowVisible(h: Hwnd) -> i32;
    fn IsIconic(h: Hwnd) -> i32;
    fn ShowWindow(h: Hwnd, command:i32)->i32;
    fn SetForegroundWindow(h:Hwnd)->i32;
    fn InvalidateRect(h:Hwnd,rect:*const Rect,erase:i32)->i32;
    fn PostMessageW(h:Hwnd,msg:u32,w:usize,l:isize)->i32;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Hwnd,
        menu: Handle,
        module: Handle,
        param: *mut c_void,
    ) -> Hwnd;
    fn DestroyWindow(h: Hwnd) -> i32;
    fn RegisterClassW(class: *const WindowClass) -> u16;
    fn DefWindowProcW(h: Hwnd, msg: u32, w: usize, l: isize) -> isize;
    fn ValidateRect(h: Hwnd, r: *const Rect) -> i32;
    fn SetLayeredWindowAttributes(h: Hwnd, key: u32, alpha: u8, flags: u32) -> i32;
    fn MessageBoxW(h: Hwnd, text: *const u16, title: *const u16, flags: u32) -> i32;
    fn GetDC(h: Hwnd) -> Hdc;
    fn ReleaseDC(h: Hwnd, dc: Hdc) -> i32;
    fn UpdateLayeredWindow(
        h: Hwnd,
        dst: Hdc,
        dst_pt: *const Point,
        size: *const Size,
        src: Hdc,
        src_pt: *const Point,
        key: u32,
        blend: *const Blend,
        flags: u32,
    ) -> i32;
    fn PeekMessageW(msg: *mut Msg, h: Hwnd, min: u32, max: u32, remove: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn WindowFromPoint(point: Point) -> Hwnd;
    fn GetAncestor(h: Hwnd, flags: u32) -> Hwnd;
    fn SystemParametersInfoW(action: u32, param: u32, data: *mut c_void, flags: u32) -> i32;
}
#[link(name = "dwmapi")]
extern "system" {
    fn DwmFlush() -> Hr;
}
#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(dc: Hdc) -> Hdc;
    fn BitBlt(
        dst: Hdc,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        src: Hdc,
        sx: i32,
        sy: i32,
        rop: u32,
    ) -> i32;
    fn DeleteDC(dc: Hdc) -> i32;
    fn CreateDIBSection(
        dc: Hdc,
        info: *const BitmapInfo,
        usage: u32,
        bits: *mut *mut c_void,
        section: Handle,
        offset: u32,
    ) -> Handle;
    fn SelectObject(dc: Hdc, obj: Handle) -> Handle;
    fn DeleteObject(obj: Handle) -> i32;
    fn SetStretchBltMode(dc: Hdc, mode: i32) -> i32;
    fn SetBrushOrgEx(dc: Hdc, x: i32, y: i32, previous: *mut Point) -> i32;
    fn StretchDIBits(
        dc: Hdc,
        dx: i32,
        dy: i32,
        dw: i32,
        dh: i32,
        sx: i32,
        sy: i32,
        sw: i32,
        sh: i32,
        bits: *const c_void,
        info: *const BitmapInfo,
        usage: u32,
        rop: u32,
    ) -> i32;
    fn GdiFlush() -> i32;
    fn GetPixel(dc: Hdc, x: i32, y: i32) -> u32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn CreateMutexW(attributes: *const c_void, initial: i32, name: *const u16) -> Handle;
    fn GetLastError() -> u32;
    fn CloseHandle(h: Handle) -> i32;
    fn GetCurrentThread() -> Handle;
    fn SetThreadPriority(thread: Handle, priority: i32) -> i32;
}
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> Hr;
    fn CoUninitialize();
    fn CoCreateInstance(
        clsid: *const Guid,
        outer: *mut c_void,
        context: u32,
        iid: *const Guid,
        object: *mut *mut c_void,
    ) -> Hr;
    fn CoTaskMemFree(p: *mut c_void);
}
#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        parent: Hwnd,
        verb: *const u16,
        file: *const u16,
        params: *const u16,
        directory: *const u16,
        show: i32,
    ) -> isize;
}

pub struct Com {
    owned: bool,
}
impl Com {
    pub fn new(sta: bool) -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(null_mut(), if sta { 2 } else { 0 }) };
        if hr == 0 || hr == 1 {
            Ok(Self { owned: true })
        } else if hr as u32 == 0x80010106 {
            Ok(Self { owned: false })
        } else {
            check(hr, "COM initialization")?;
            Ok(Self { owned: false })
        }
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.owned {
            unsafe { CoUninitialize() }
        }
    }
}
pub struct Instance(Handle);
impl Instance {
    pub fn acquire() -> Result<Self, String> {
        let name = wide("Local\\StillwaveDesktopInstance");
        let (h, last) = unsafe {
            let h = CreateMutexW(null(), 0, name.as_ptr());
            (h, GetLastError())
        };
        if h == 0 {
            return Err(error("Create mutex"));
        }
        if last == 183 {
            unsafe { CloseHandle(h) };
            return Err("Veyra is already running. Open it from the tray.".into());
        }
        Ok(Self(h))
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}
pub fn alert(message: &str) {
    unsafe {
        MessageBoxW(0, wide(message).as_ptr(), wide("Veyra").as_ptr(), 0x40);
    }
}
pub fn open_site(url: &str) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Enter a valid HTTP or HTTPS address".into());
    }
    let r = unsafe {
        ShellExecuteW(
            0,
            wide("open").as_ptr(),
            wide(url).as_ptr(),
            null(),
            null(),
            1,
        )
    };
    if r <= 32 {
        Err("Unable to open the website".into())
    } else {
        Ok(())
    }
}
pub fn log(message: &str) {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _guard = LOCK.get_or_init(|| Mutex::new(())).lock().ok();
    let path = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.join("wallpaper-diagnostics.log")))
        .unwrap_or_else(|| std::env::temp_dir().join("wallpaper-diagnostics.log"));
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let _ = writeln!(f, "{time} RUST {message}");
    }
}
pub fn pump_messages() {
    unsafe {
        let mut msg: Msg = zeroed();
        while PeekMessageW(&mut msg, 0, 0, 0, 1) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
pub fn lower_thread_priority() {
    unsafe {
        SetThreadPriority(GetCurrentThread(), -1);
    }
}

#[derive(Debug, Clone)]
pub struct Monitor {
    pub id: String,
    pub bounds: Rect,
    pub primary: bool,
}
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn callback(h: Handle, _: Hdc, _: *mut Rect, lp: isize) -> i32 {
        let result = &mut *(lp as *mut Vec<Monitor>);
        let mut i: MonitorInfo = zeroed();
        i.size = size_of::<MonitorInfo>() as u32;
        if GetMonitorInfoW(h, &mut i) != 0 {
            let n = i.device.iter().position(|v| *v == 0).unwrap_or(32);
            result.push(Monitor {
                id: String::from_utf16_lossy(&i.device[..n]),
                bounds: i.monitor,
                primary: i.flags & 1 != 0,
            });
        }
        1
    }
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        EnumDisplayMonitors(0, null(), callback, &mut list as *mut Vec<Monitor> as isize);
    };
    list.sort_by_key(|m| (!m.primary, m.bounds.left, m.bounds.top));
    list
}

const WS_CHILD: u32 = 0x40000000;
const WS_CLIPSIBLINGS: u32 = 0x04000000;
const WS_EX_LAYERED: u32 = 0x80000;
const WS_EX_TRANSPARENT: u32 = 0x20;
const WS_EX_NOACTIVATE: u32 = 0x08000000;
const WS_EX_TOOLWINDOW: u32 = 0x80;
#[derive(Clone, Copy, Debug)]
struct DesktopLayer {
    parent: Hwnd,
    icons: Hwnd,
    worker: Hwnd,
    icon_root: Hwnd,
    raised: bool,
}
fn child(parent: Hwnd, name: &str) -> Hwnd {
    unsafe { FindWindowExW(parent, 0, wide(name).as_ptr(), null()) }
}
impl DesktopLayer {
    fn find() -> Result<Self, String> {
        let prog = unsafe { FindWindowW(wide("Progman").as_ptr(), null()) };
        if prog == 0 {
            return Err("Explorer desktop not available".into());
        }
        let mut icons = child(prog, "SHELLDLL_DefView");
        let mut worker = child(prog, "WorkerW");
        if icons == 0 || worker == 0 {
            let mut reply = 0;
            unsafe {
                SendMessageTimeoutW(prog, 0x052c, 0xD, 0, 2, 1000, &mut reply);
                SendMessageTimeoutW(prog, 0x052c, 0xD, 1, 2, 1000, &mut reply);
            };
            std::thread::sleep(Duration::from_millis(50));
            icons = child(prog, "SHELLDLL_DefView");
            worker = child(prog, "WorkerW");
        }
        if icons != 0 && (worker != 0 || unsafe { GetWindowLongPtrW(prog, -20) } & 0x00200000 != 0)
        {
            return Ok(Self {
                parent: prog,
                icons,
                worker,
                icon_root: prog,
                raised: true,
            });
        }
        unsafe extern "system" fn visit(h: Hwnd, lp: isize) -> i32 {
            let icon = child(h, "SHELLDLL_DefView");
            if icon != 0 {
                let worker = FindWindowExW(0, h, wide("WorkerW").as_ptr(), null());
                if worker != 0 {
                    *(lp as *mut Option<DesktopLayer>) = Some(DesktopLayer {
                        parent: worker,
                        icons: icon,
                        worker,
                        icon_root: h,
                        raised: false,
                    });
                    return 0;
                }
            }
            1
        }
        let mut reply = 0;
        unsafe {
            SendMessageTimeoutW(prog, 0x052c, 0, 0, 2, 1000, &mut reply);
        };
        let mut found = None;
        unsafe {
            EnumWindows(visit, &mut found as *mut Option<Self> as isize);
        };
        found.ok_or_else(|| "No safe Explorer wallpaper layer found".into())
    }
    fn refresh(&mut self) {
        if self.raised {
            self.icons = child(self.parent, "SHELLDLL_DefView");
            self.worker = child(self.parent, "WorkerW");
        }
    }
    fn place(&mut self, h: Hwnd, b: Rect) -> Result<(), String> {
        self.refresh();
        let mut p = Point {
            x: b.left,
            y: b.top,
        };
        if unsafe { GetParent(h) } != self.parent
            || unsafe { ScreenToClient(self.parent, &mut p) } == 0
        {
            return Err("Desktop parent or coordinates changed".into());
        }
        if self.raised && self.icons == 0 {
            return Err("Desktop icon layer disappeared".into());
        }
        let after = if self.raised { self.icons } else { 0 };
        if unsafe { SetWindowPos(h, after, p.x, p.y, b.width(), b.height(), 0x0010 | 0x0040) } == 0
        {
            return Err(error("Position wallpaper"));
        }
        self.reorder(h)?;
        if unsafe { IsWindowVisible(h) } == 0 {
            return Err("Native wallpaper window is hidden".into());
        }
        Ok(())
    }
    fn alternate(self) -> Option<Self> {
        // A raised Explorer exposes both a direct composition slot and a wallpaper WorkerW.
        // Never move the shell's own windows to make our surface visible.
        if self.raised && self.worker != 0 && unsafe { IsWindow(self.worker) } != 0 {
            Some(Self {
                parent: self.worker,
                icons: self.icons,
                worker: self.worker,
                icon_root: self.icon_root,
                raised: false,
            })
        } else {
            None
        }
    }
    fn reorder(&mut self, h: Hwnd) -> Result<(), String> {
        if unsafe { IsWindow(h) } == 0
            || unsafe { IsWindow(self.parent) } == 0
            || unsafe { GetParent(h) } != self.parent
        {
            return Err("Explorer replaced the desktop layer".into());
        }
        self.refresh();
        if self.raised {
            if self.icons == 0 {
                return Err("Explorer icon layer not found".into());
            }
            unsafe {
                // Multiple monitors may share the same sibling slot. Do not
                // reshuffle a correctly placed surface on every maintenance tick.
                let mut sibling=GetWindow(self.icons,2); // GW_HWNDNEXT
                let mut in_slot=false;
                while sibling!=0 && sibling!=self.worker {
                    if sibling==h {in_slot=true;break;}
                    sibling=GetWindow(sibling,2);
                }
                if !in_slot && SetWindowPos(h, self.icons, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010) == 0 {
                    return Err(error("Reorder wallpaper"));
                }
            }
        }
        Ok(())
    }
}

// Stable backing state shared with the native WM_PAINT handler; the box stays
// at the same address when Surface moves between local variables and the map.
struct PaintBacking {dc:Hdc,width:i32,height:i32}

unsafe extern "system" fn surface_proc(h: Hwnd, msg: u32, w: usize, l: isize) -> isize {
    match msg {
        0x14 => 1,
        0x84 => -1,
        0x0f => {
            let mut ps:PaintStruct=zeroed();
            let target=BeginPaint(h,&mut ps);
            let backing=GetWindowLongPtrW(h,-21) as *const PaintBacking; // GWLP_USERDATA
            if target!=0 && !backing.is_null() {
                let frame=&*backing;
                let left=ps.rect.left.clamp(0,frame.width);
                let top=ps.rect.top.clamp(0,frame.height);
                let right=ps.rect.right.clamp(left,frame.width);
                let bottom=ps.rect.bottom.clamp(top,frame.height);
                if frame.dc!=0 && right>left && bottom>top {
                    BitBlt(target,left,top,right-left,bottom-top,frame.dc,left,top,0x00cc0020);
                }
            }
            EndPaint(h,&ps);
            0
        }
        _ => DefWindowProcW(h, msg, w, l),
    }
}
fn surface_class() -> Result<Vec<u16>, String> {
    let name = wide("StillwaveRustDesktopSurface");
    static REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();
    REGISTERED
        .get_or_init(|| unsafe {
            let c = WindowClass {
                style: 0,
                proc: surface_proc,
                class_extra: 0,
                window_extra: 0,
                instance: GetModuleHandleW(null()),
                icon: 0,
                cursor: 0,
                brush: 0,
                menu: null(),
                name: name.as_ptr(),
            };
            if RegisterClassW(&c) == 0
                && std::io::Error::last_os_error().raw_os_error() != Some(1410)
            {
                Err(error("Register desktop surface"))
            } else {
                Ok(())
            }
        })
        .clone()?;
    Ok(name)
}
pub struct Surface {
    layer: DesktopLayer,
    bounds: Rect,
    hwnd: Hwnd,
    screen: Hdc,
    dc: Hdc,
    dib: Handle,
    old: Handle,
    bits: *mut u32,
    converted: Vec<u32>,
    mode: u8,
    backing:Box<PaintBacking>,
}
impl Surface {
    pub fn new(bounds: Rect) -> Result<Self, String> {
        let layer = DesktopLayer::find()?;
        Self::with_layer(bounds, layer, if layer.raised { 1 } else { 2 })
    }
    pub fn alternate(bounds: Rect, attempt: u8) -> Result<Self, String> {
        let layer = DesktopLayer::find()?;
        if attempt == 1 {
            Self::with_layer(bounds, layer, 0)
        } else {
            Self::with_layer(
                bounds,
                layer
                    .alternate()
                    .ok_or("No alternate Explorer wallpaper slot")?,
                2,
            )
        }
    }
    fn with_layer(bounds: Rect, layer: DesktopLayer, mode: u8) -> Result<Self, String> {
        let mut s = Self {
            layer,
            bounds,
            hwnd: 0,
            screen: 0,
            dc: 0,
            dib: 0,
            old: 0,
            bits: null_mut(),
            converted: Vec::new(),
            mode,
            backing:Box::new(PaintBacking{dc:0,width:bounds.width(),height:bounds.height()}),
        };
        let mut p = Point {
            x: bounds.left,
            y: bounds.top,
        };
        unsafe {
            if ScreenToClient(layer.parent, &mut p) == 0 {
                return Err(error("Desktop coordinates"));
            }
            let class = surface_class()?;
            s.hwnd = CreateWindowExW(
                (if mode == 2 { 0 } else { WS_EX_LAYERED })
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                wide("Veyra Rust frame").as_ptr(),
                WS_CHILD | WS_CLIPSIBLINGS,
                p.x,
                p.y,
                bounds.width(),
                bounds.height(),
                layer.parent,
                0,
                GetModuleHandleW(null()),
                null_mut(),
            );
            if s.hwnd == 0 {
                return Err(error("Create desktop frame window"));
            }
            if mode == 1 && SetLayeredWindowAttributes(s.hwnd, 0, 255, 2) == 0 {
                return Err(error("Redirect desktop layer"));
            }
            s.screen = GetDC(0);
            s.dc = CreateCompatibleDC(s.screen);
            let mut addr = null_mut();
            let info = BitmapInfo::new(bounds.width(), bounds.height());
            s.dib = CreateDIBSection(s.screen, &info, 0, &mut addr, 0, 0);
            s.bits = addr.cast();
            if s.dc == 0 || s.dib == 0 || s.bits.is_null() {
                return Err(error("Allocate desktop bitmap"));
            }
            s.old = SelectObject(s.dc, s.dib);
            SetStretchBltMode(s.dc, 3);
            if mode!=0 {
                s.backing.dc=s.dc;
                SetWindowLongPtrW(s.hwnd,-21,(&*s.backing as *const PaintBacking) as isize);
            }
        }
        log(&format!(
            "Created desktop surface hwnd={} layer={:?} monitor={:?}",
            s.hwnd, layer, bounds
        ));
        Ok(s)
    }
    pub fn present(&mut self, frame: &Frame) -> Result<(), String> {
        if frame.width == 0
            || frame.height == 0
            || frame.rgba.len() != frame.width as usize * frame.height as usize * 4
        {
            return Err("Invalid video frame".into());
        }
        let w = self.bounds.width();
        let h = self.bounds.height();
        let native = w == frame.width as i32 && h == frame.height as i32;
        let scale = (w as f64 / frame.width as f64).max(h as f64 / frame.height as f64);
        let sw = ((w as f64 / scale).round() as i32).clamp(1, frame.width as i32);
        let sh = ((h as f64 / scale).round() as i32).clamp(1, frame.height as i32);
        unsafe {
            if native {
                // Native-size frames can write straight into the top-down DIB.
                // No extra monitor-sized staging allocation or GDI resampling.
                GdiFlush();
                if self.converted.capacity() != 0 { self.converted=Vec::new(); }
                for (dst,p) in std::slice::from_raw_parts_mut(self.bits,w as usize*h as usize).iter_mut().zip(frame.rgba.chunks_exact(4)) {
                    *dst=0xff000000 | (p[0] as u32)<<16 | (p[1] as u32)<<8 | p[2] as u32;
                }
            } else {
            self.converted.clear();
            self.converted.extend(frame.rgba.chunks_exact(4).map(|p|0xff000000 | (p[0] as u32)<<16 | (p[1] as u32)<<8 | p[2] as u32));
            let info = BitmapInfo::new(frame.width as i32, frame.height as i32);
            // Use HALFTONE for real resizing instead of COLORONCOLOR point sampling.
            if sw != w || sh != h {
                SetStretchBltMode(self.dc, 4);
                SetBrushOrgEx(self.dc, 0, 0, null_mut());
            } else {
                SetStretchBltMode(self.dc, 3);
            }
            let n = StretchDIBits(
                self.dc,
                0,
                0,
                w,
                h,
                (frame.width as i32 - sw) / 2,
                (frame.height as i32 - sh) / 2,
                sw,
                sh,
                self.converted.as_ptr().cast(),
                &info,
                0,
                0x00cc0020,
            );
            if n == 0 || n == -1 {
                return Err(error("Stretch desktop frame"));
            }
            GdiFlush();
            }
            if self.mode != 0 {
                return self.paint_frame();
            }
            /* GDI does not promise to preserve alpha; the raised desktop requires a real opaque per-pixel layer. */
            if !native {
                for p in std::slice::from_raw_parts_mut(self.bits, w as usize * h as usize) {
                    *p |= 0xff000000;
                }
            }
            let blend = Blend {
                op: 0,
                flags: 0,
                alpha: 255,
                format: 1,
            };
            if UpdateLayeredWindow(
                self.hwnd,
                self.screen,
                null(),
                &Size { cx: w, cy: h },
                self.dc,
                &Point::default(),
                0,
                &blend,
                2,
            ) == 0
            {
                return Err(error("Submit layered frame"));
            }
        }
        Ok(())
    }
    fn paint_frame(&self) -> Result<(), String> {
        unsafe {
            if IsWindowVisible(self.hwnd) == 0 {
                return Ok(());
            }
            let dc = GetDC(self.hwnd);
            if dc == 0 {
                return Err(error("Get desktop frame DC"));
            }
            let ok = BitBlt(
                dc,
                0,
                0,
                self.bounds.width(),
                self.bounds.height(),
                self.dc,
                0,
                0,
                0x00cc0020,
            );
            ReleaseDC(self.hwnd, dc);
            if ok == 0 {
                return Err(error("Paint desktop frame"));
            }
            GdiFlush();
        }
        Ok(())
    }
    pub fn show(&mut self) -> Result<(), String> {
        self.layer.place(self.hwnd, self.bounds)?;
        if self.mode != 0 {
            self.paint_frame()?;
        }
        unsafe {
            DwmFlush();
        }
        Ok(())
    }
    pub fn maintain(&mut self) -> Result<(), String> {
        self.layer.reorder(self.hwnd)?;
        // Explorer can hide or reposition a live child when themes, slideshow,
        // monitors or desktop state change. Restore it without replacing the frame.
        let mut actual=Rect::default();
        let needs_place=unsafe {IsWindowVisible(self.hwnd)==0 || GetWindowRect(self.hwnd,&mut actual)==0 || actual!=self.bounds};
        if needs_place {
            self.layer.place(self.hwnd,self.bounds)?;
            if self.mode !=0 {self.paint_frame()?;}
        }
        Ok(())
    }
    /// Only call a frame visible if actual screen pixels match while the desktop is exposed.
    pub fn probe_against(&self, base: Option<&Frame>) -> Option<(u32, u32)> {
        unsafe {
            DwmFlush();
        }
        let mut eligible = 0;
        let mut matched = 0;
        let w = self.bounds.width();
        let h = self.bounds.height();
        let scale = base.map(|f|(w as f64 / f.width as f64).max(h as f64 / f.height as f64));
        for (fx, fy) in [
            (0.23, 0.30),
            (0.52, 0.23),
            (0.72, 0.48),
            (0.35, 0.72),
            (0.81, 0.77),
            (0.12, 0.57),
            (0.46, 0.52),
            (0.87, 0.28),
            (0.62, 0.84),
        ] {
            let x = (w as f32 * fx) as i32;
            let y = (h as f32 * fy) as i32;
            let p = Point {
                x: self.bounds.left + x,
                y: self.bounds.top + y,
            };
            unsafe {
                let hwnd = WindowFromPoint(p);
                let root = GetAncestor(hwnd, 2);
                if root != self.layer.parent && root != self.layer.icon_root {
                    continue;
                }
                let pixel = GetPixel(self.screen, p.x, p.y);
                if pixel == 0xffffffff {
                    continue;
                }
                let expected = *self.bits.add((y * w + x) as usize);
                let r = ((expected >> 16) & 255) as i32;
                let g = ((expected >> 8) & 255) as i32;
                let b = (expected & 255) as i32;
                if let (Some(base),Some(scale))=(base,scale) {
                let bx = ((base.width as f64 - w as f64 / scale) / 2.0 + x as f64 / scale)
                    .clamp(0.0, base.width as f64 - 1.0) as usize;
                let by = ((base.height as f64 - h as f64 / scale) / 2.0 + y as f64 / scale)
                    .clamp(0.0, base.height as f64 - 1.0) as usize;
                let q = (by * base.width as usize + bx) * 4;
                let change = (r - base.rgba[q] as i32).abs()
                    + (g - base.rgba[q + 1] as i32).abs()
                    + (b - base.rgba[q + 2] as i32).abs();
                if change < 35 {
                    continue;
                }
                }
                let delta = (r - (pixel & 255) as i32).abs()
                    + (g - ((pixel >> 8) & 255) as i32).abs()
                    + (b - ((pixel >> 16) & 255) as i32).abs();
                eligible += 1;
                if delta < 30 {
                    matched += 1;
                }
            }
        }
        if eligible >= 2 {
            Some((matched, eligible))
        } else {
            None
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if self.hwnd != 0 {
                SetWindowLongPtrW(self.hwnd,-21,0);
                DestroyWindow(self.hwnd);
            }
            if self.old != 0 && self.dc != 0 {
                SelectObject(self.dc, self.old);
            }
            if self.dib != 0 {
                DeleteObject(self.dib);
            }
            if self.dc != 0 {
                DeleteDC(self.dc);
            }
            if self.screen != 0 {
                ReleaseDC(0, self.screen);
            }
        }
    }
}

const CLSID_WALLPAPER: Guid = guid(
    0xc2cf3110,
    0x460e,
    0x4fc1,
    [0xb9, 0xd0, 0x8a, 0x1c, 0x0c, 0x9c, 0xc4, 0xbd],
);
const IID_WALLPAPER: Guid = guid(
    0xb92b56a9,
    0x8b55,
    0x4e14,
    [0x9a, 0x89, 0x01, 0x99, 0xbb, 0xb6, 0xf9, 0x3b],
);
struct WallpaperCom(*mut c_void);
impl WallpaperCom {
    fn new() -> Result<Self, String> {
        let mut p = null_mut();
        check(
            unsafe { CoCreateInstance(&CLSID_WALLPAPER, null_mut(), 23, &IID_WALLPAPER, &mut p) },
            "IDesktopWallpaper",
        )?;
        Ok(Self(p))
    }
    fn count(&self) -> Result<u32, String> {
        let mut n = 0;
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hr = slot(self.0, 6);
            check(f(self.0, &mut n), "Get monitor count")?;
        }
        Ok(n)
    }
    fn id(&self, n: u32) -> Result<String, String> {
        let mut p = null_mut();
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut u16) -> Hr =
                slot(self.0, 5);
            check(f(self.0, n, &mut p), "Get monitor ID")?;
            Ok(take_wide(p))
        }
    }
    fn rect(&self, id: &str) -> Result<Rect, String> {
        let mut r = Rect::default();
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *const u16, *mut Rect) -> Hr =
                slot(self.0, 7);
            check(f(self.0, wide(id).as_ptr(), &mut r), "Get monitor bounds")?;
        }
        Ok(r)
    }
    fn get(&self, id: &str) -> Result<String, String> {
        let mut p = null_mut();
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut u16) -> Hr =
                slot(self.0, 4);
            check(
                f(self.0, wide(id).as_ptr(), &mut p),
                "Get desktop wallpaper",
            )?;
            Ok(take_wide(p))
        }
    }
    fn set(&self, id: &str, path: Option<&Path>) -> Result<(), String> {
        let data = path.map(wide_path);
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *const u16, *const u16) -> Hr =
                slot(self.0, 3);
            check(
                f(
                    self.0,
                    wide(id).as_ptr(),
                    data.as_ref().map_or(null(), |v| v.as_ptr()),
                ),
                "Set desktop wallpaper",
            )
        }
    }
}
impl Drop for WallpaperCom {
    fn drop(&mut self) {
        unsafe { release(self.0) }
    }
}
unsafe fn take_wide(p: *mut u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    while *p.add(len) != 0 {
        len += 1
    }
    let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
    CoTaskMemFree(p.cast());
    s
}
fn same_path(actual: &str, wanted: &Path) -> bool {
    actual.eq_ignore_ascii_case(&wanted.to_string_lossy())
        || match (std::fs::canonicalize(actual), std::fs::canonicalize(wanted)) {
            (Ok(a), Ok(b)) => a
                .to_string_lossy()
                .eq_ignore_ascii_case(&b.to_string_lossy()),
            _ => false,
        }
}
fn spi_get() -> Result<String, String> {
    let mut buffer = vec![0u16; 32768];
    if unsafe { SystemParametersInfoW(0x73, buffer.len() as u32, buffer.as_mut_ptr().cast(), 0) }
        == 0
    {
        return Err(error("Read Windows wallpaper"));
    }
    let len = buffer.iter().position(|v| *v == 0).unwrap_or(buffer.len());
    Ok(String::from_utf16_lossy(&buffer[..len]))
}
fn spi_set(path: &Path) -> Result<(), String> {
    let mut data = wide_path(path);
    if unsafe { SystemParametersInfoW(0x14, 0, data.as_mut_ptr().cast(), 3) } == 0 {
        return Err(error("Set Windows wallpaper"));
    }
    Ok(())
}
pub struct StaticWallpapers {
    original: HashMap<String, String>,
    original_spi: Option<String>,
}
impl StaticWallpapers {
    pub fn new() -> Self {
        Self {
            original: HashMap::new(),
            original_spi: None,
        }
    }
    fn set_com(&mut self, monitor: &Monitor, path: &Path) -> Result<(), String> {
        let api = WallpaperCom::new()?;
        for n in 0..api.count()? {
            let id = api.id(n)?;
            if api.rect(&id)? == monitor.bounds {
                let previous = api.get(&id)?;
                self.original.entry(id.clone()).or_insert(previous);
                api.set(&id, Some(path))?;
                let actual = api.get(&id)?;
                if !same_path(&actual, path) {
                    return Err(format!(
                        "Windows returned a different wallpaper path: {actual}"
                    ));
                }
                log(&format!(
                    "COM wallpaper confirmed on {}: {actual}",
                    monitor.id
                ));
                return Ok(());
            }
        }
        Err("Windows could not match monitor geometry".into())
    }
    pub fn set(&mut self, monitor: &Monitor, path: &Path) -> Result<(), String> {
        if !path.is_file() {
            return Err(format!("Wallpaper file does not exist: {}", path.display()));
        }
        match self.set_com(monitor, path) {
            Ok(()) => Ok(()),
            Err(com_error) => {
                // SPI changes the entire desktop; never use it for an individual multi-monitor assignment.
                if monitors().len() != 1 {
                    return Err(com_error);
                }
                log(&format!(
                    "COM wallpaper failed; trying single-display fallback: {com_error}"
                ));
                if self.original_spi.is_none() {
                    self.original_spi = Some(match self.original.values().next() {
                        Some(p) => p.clone(),
                        None => spi_get()?,
                    });
                }
                spi_set(path).map_err(|e| format!("{com_error}; {e}"))?;
                let actual = spi_get()?;
                if !same_path(&actual, path) {
                    return Err(format!(
                        "Windows fallback did not confirm the requested image: {actual}"
                    ));
                }
                log(&format!("SPI wallpaper confirmed: {actual}"));
                Ok(())
            }
        }
    }
    pub fn restore(&mut self) -> Result<(), String> {
        let mut errors = Vec::new();
        if let Some(path) = self.original_spi.clone() {
            match spi_set(Path::new(&path)) {
                Ok(()) => self.original_spi = None,
                Err(e) => errors.push(e),
            }
        }
        if !self.original.is_empty() {
            match WallpaperCom::new() {
                Ok(api) => self.original.retain(|id, path| {
                    let result = if path.is_empty() {
                        api.set(id, None)
                    } else {
                        api.set(id, Some(Path::new(path.as_str())))
                    };
                    if let Err(e) = result {
                        errors.push(e);
                        true
                    } else {
                        false
                    }
                }),
                Err(e) => errors.push(e),
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}
