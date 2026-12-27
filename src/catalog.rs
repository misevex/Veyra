//! Public MotionBGs catalog. Bounded HTTPS reads run off the UI thread.
use crate::{model::{Frame, Wallpaper}, win};
use std::{collections::HashSet, ffi::c_void, fs::{self, File}, hash::{Hash,Hasher}, io::{Read, Write}, path::{Path,PathBuf}, ptr::null, time::Duration};
use url::Url;

pub const HOME: &str = "https://motionbgs.com/";
const UA: &str = concat!("Veyra/", env!("CARGO_PKG_VERSION"), " (Windows; wallpaper catalog)");
type Internet = *mut c_void;
#[link(name = "wininet")]
extern "system" {
    fn InternetOpenW(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> Internet;
    fn InternetOpenUrlW(session: Internet, url: *const u16, headers: *const u16, length: u32, flags: u32, context: usize) -> Internet;
    fn InternetSetOptionW(handle: Internet, option: u32, buffer: *const c_void, length: u32) -> i32;
    fn InternetReadFile(handle: Internet, buffer: *mut c_void, size: u32, read: *mut u32) -> i32;
    fn HttpQueryInfoW(handle: Internet, level: u32, buffer: *mut c_void, length: *mut u32, index: *mut u32) -> i32;
    fn InternetCloseHandle(handle: Internet) -> i32;
}
struct Handle(Internet);
impl Drop for Handle { fn drop(&mut self) { if !self.0.is_null() { unsafe { InternetCloseHandle(self.0); } } } }
fn net_error() -> String { std::io::Error::last_os_error().to_string() }
fn allowed(u: &Url) -> bool {
    u.scheme() == "https" && u.username().is_empty() && u.password().is_none() && u.port().is_none() && u.host_str().is_some_and(|h| h == "motionbgs.com" || h.ends_with(".motionbgs.com"))
}
fn resolve(base: &Url, value: &str) -> Option<Url> {
    let mut u = base.join(&entities(value.trim())).ok()?;
    u.set_fragment(None);
    allowed(&u).then_some(u)
}
fn header(h: Internet, level: u32) -> Option<String> {
    let mut b = [0u16; 4096]; let mut n = (b.len()*2) as u32;
    if unsafe { HttpQueryInfoW(h, level, b.as_mut_ptr().cast(), &mut n, std::ptr::null_mut()) } == 0 { return None; }
    Some(String::from_utf16_lossy(&b[..((n as usize/2).min(b.len()))]).trim_end_matches('\0').to_owned())
}
struct Response { request: Handle, _session: Handle, content_type: String, length: Option<u64> }
impl Read for Response {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut count = 0;
        if unsafe { InternetReadFile(self.request.0, buf.as_mut_ptr().cast(), buf.len().min(u32::MAX as usize) as u32, &mut count) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(count as usize)
    }
}
fn request(url: &str) -> Result<Response, String> {
    let mut u = Url::parse(url).map_err(|e| e.to_string())?;
    let session = Handle(unsafe { InternetOpenW(win::wide(UA).as_ptr(), 0, null(), null(), 0) });
    if session.0.is_null() { return Err(net_error()); }
    for (option, ms) in [(2, 6500u32), (5, 8000), (6, 10000)] {
        unsafe { InternetSetOptionW(session.0, option, (&ms as *const u32).cast(), 4); }
    }
    for _ in 0..5 {
        if !allowed(&u) { return Err("Untrusted wallpaper source URL".into()); }
        // Reload, no UI/cookies/auth/cache writes; verify TLS and redirects normally.
        let flags = 0x80000000 | 0x00200000 | 0x00080000 | 0x00040000 | 0x00000200 | 0x04000000;
        let req = Handle(unsafe { InternetOpenUrlW(session.0, win::wide(u.as_str()).as_ptr(), null(), 0, flags, 0) });
        if req.0.is_null() { return Err(net_error()); }
        let mut status = 0u32; let mut n = 4;
        if unsafe { HttpQueryInfoW(req.0, 19 | 0x20000000, (&mut status as *mut u32).cast(), &mut n, std::ptr::null_mut()) } == 0 { return Err(net_error()); }
        if (300..400).contains(&status) {
            let target = header(req.0, 33).ok_or("Missing redirect")?;
            u = resolve(&u, &target).ok_or("Redirect outside MotionBGs")?;
            continue;
        }
        if status != 200 { return Err(format!("MotionBGs returned HTTP {status}")); }
        let content_type = header(req.0, 1).unwrap_or_default().to_ascii_lowercase();
        let length = header(req.0, 5).and_then(|v| v.trim().parse::<u64>().ok()).filter(|n| *n > 0);
        return Ok(Response { request: req, _session: session, content_type, length });
    }
    Err("Too many redirects".into())
}
fn bytes(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut b = Vec::new();
    request(url)?.take(limit+1).read_to_end(&mut b).map_err(|e| e.to_string())?;
    if b.len() as u64 > limit { return Err("Response exceeds size limit".into()); }
    Ok(b)
}
fn html(url: &str) -> Result<String, String> { Ok(String::from_utf8_lossy(&bytes(url, 5_000_000)?).into_owned()) }

#[derive(Clone, Debug)]
pub struct Entry { pub title: String, pub url: String, pub thumb: Option<String>, pub quality: String }
fn entities(s: &str) -> String {
    let mut out = String::new(); let mut remaining = s;
    while let Some(i) = remaining.find('&') {
        out.push_str(&remaining[..i]); remaining = &remaining[i..];
        let decoded = remaining.find(';').filter(|n| *n < 13).and_then(|n| {
            let body = &remaining[1..n];
            let c = match body { "amp" => Some('&'), "lt" => Some('<'), "gt" => Some('>'), "quot" => Some('"'), "apos" => Some('\''), "nbsp" => Some(' '), _ => body.strip_prefix("#x").and_then(|v|u32::from_str_radix(v,16).ok()).or_else(||body.strip_prefix('#')?.parse().ok()).and_then(char::from_u32) };
            c.map(|c| (c, n+1))
        });
        if let Some((c,n)) = decoded { out.push(c); remaining = &remaining[n..]; } else { out.push('&'); remaining = &remaining[1..]; }
    }
    out.push_str(remaining); out
}
fn plain(s: &str) -> String {
    let mut inside = false; let mut out = String::new();
    for c in s.chars() { if c == '<' { inside=true; out.push(' '); } else if c == '>' { inside=false; } else if !inside { out.push(c); } }
    entities(&out).split_whitespace().collect::<Vec<_>>().join(" ")
}
fn attr(tag: &str, key: &str) -> Option<String> {
    let b = tag.as_bytes(); let mut i = 0;
    while i < b.len() && !b[i].is_ascii_whitespace() { i+=1; }
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') { i+=1; }
        let start=i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i]!=b'=' && b[i]!=b'>' { i+=1; }
        if start==i { break; }
        let name=&tag[start..i];
        while i < b.len() && b[i].is_ascii_whitespace() { i+=1; }
        if i>=b.len() || b[i]!=b'=' { continue; }
        i+=1; while i<b.len() && b[i].is_ascii_whitespace() { i+=1; }
        if i>=b.len(){break;}
        let quote=b[i]; let quoted=quote==b'\'' || quote==b'"'; if quoted {i+=1;}
        let begin=i; while i<b.len() && if quoted {b[i]!=quote} else {!b[i].is_ascii_whitespace() && b[i]!=b'>'} { i+=1; }
        if name.eq_ignore_ascii_case(key) { return Some(tag[begin..i].to_owned()); }
        if quoted && i<b.len() {i+=1;}
    } None
}
fn anchors(doc: &str) -> Vec<(&str, &str)> {
    let lower=doc.to_ascii_lowercase(); let mut i=0; let mut result=Vec::new();
    while let Some(n)=lower[i..].find("<a") {
        let start=i+n; i=start+2;
        if !lower.as_bytes().get(i).is_some_and(|b|b.is_ascii_whitespace()) { continue; }
        let Some(end)=lower[i..].find('>').map(|v|i+v) else {break};
        let Some(close)=lower[end+1..].find("</a>").map(|v|end+1+v) else {break};
        result.push((&doc[start..end], &doc[end+1..close])); i=close+4;
    } result
}
fn image_tag(body: &str) -> Option<&str> {
    let lower=body.to_ascii_lowercase(); let start=lower.find("<img")?; let end=lower[start..].find('>')?+start; Some(&body[start..end])
}
fn photo_url(base: &Url, tag: &str) -> Option<String> {
    for key in ["data-src", "data-lazy-src", "src", "data-srcset", "srcset"] {
        if let Some(value)=attr(tag,key) { if let Some(first)=value.split_whitespace().next() { if let Some(u)=resolve(base,first.trim_end_matches(',')) { return Some(u.to_string()); } } }
    } None
}
fn parse_catalog(doc: &str) -> Vec<Entry> {
    let base=Url::parse(HOME).unwrap(); let mut seen=HashSet::new(); let mut result=vec![];
    for (tag, body) in anchors(doc) {
        let Some(url)=attr(tag,"href").and_then(|h|resolve(&base,&h)) else {continue};
        // Wallpaper detail pages use a single slug, not category or asset URLs.
        let slug=url.path().trim_matches('/');
        if slug.is_empty() || slug.bytes().all(|b|b.is_ascii_digit()) || slug.contains('/') || slug.contains('.') || slug.contains(':') || slug == "4k" || url.query().is_some(){continue;}
        let photo=image_tag(body);
        let body_text=plain(body);
        let title=attr(tag,"title").or_else(||photo.and_then(|p|attr(p,"alt"))).map(|s|entities(&s)).filter(|s|!s.trim().is_empty()).unwrap_or_else(||body_text.clone());
        let all=format!("{body_text} {title}").to_ascii_lowercase();
        let quality=if all.split(|c:char|!c.is_ascii_alphanumeric()).any(|s|s=="4k") {"4K"} else if all.split(|c:char|!c.is_ascii_alphanumeric()).any(|s|s=="hd") {"HD"} else {continue};
        let cleaned=title.trim().trim_end_matches(" 4K").trim_end_matches(" HD").trim_end_matches(" Live Wallpaper").trim_end_matches(" live wallpaper").trim();
        if cleaned.len()<3 || cleaned.len()>200 || !seen.insert(url.to_string()) {continue;}
        result.push(Entry{title:cleaned.to_owned(),url:url.to_string(),thumb:photo.and_then(|t|photo_url(&base,t)),quality:quality.into()});
        if result.len()>=100 {break;}
    } result
}
pub const CATEGORIES: [(&str, &str); 11] = [("Latest", HOME), ("Nature", "https://motionbgs.com/tag:nature/"), ("Cars", "https://motionbgs.com/tag:car/"), ("Gaming", "https://motionbgs.com/tag:games/"), ("Anime", "https://motionbgs.com/tag:anime/"), ("Space", "https://motionbgs.com/tag:space/"),("Rain","https://motionbgs.com/tag:rain/"),("Landscape","https://motionbgs.com/tag:landscape/"),("Ocean","https://motionbgs.com/tag:ocean/"),("Pixel","https://motionbgs.com/tag:pixel/"),("Beach","https://motionbgs.com/tag:beach/")];
pub const MAX_PAGES: usize = 500;
#[derive(Clone,Debug)]
pub struct Batch {pub entries:Vec<Entry>,pub has_next:bool,pub cached:bool}
fn page_url(category:usize,page:usize)->String {
    let base=CATEGORIES.get(category).unwrap_or(&CATEGORIES[0]).1;
    if page<=1 {base.into()} else {format!("{base}{page}/")}
}
fn page_path(dir:&Path,category:usize,page:usize)->PathBuf {
    dir.join("ExploreCache").join(format!("page-{category}-{page}.tsv"))
}
fn field(s:&str)->String {s.replace(['\t','\n','\r']," ")}
fn write_batch(dir:&Path,category:usize,page:usize,batch:&Batch) {
    let path=page_path(dir,category,page);
    if fs::create_dir_all(path.parent().unwrap()).is_err(){return;}
    let mut text=format!("VEYRA1\t{}\n",u8::from(batch.has_next));
    for e in &batch.entries {
        text.push_str(&format!("{}\t{}\t{}\t{}\n",field(&e.title),field(&e.url),field(e.thumb.as_deref().unwrap_or("")),e.quality));
    }
    let _=fs::write(path,text);
}
pub fn cached_page(dir:&Path,category:usize,page:usize)->Option<Batch> {
    let path=page_path(dir,category,page);
    if fs::metadata(&path).ok()?.len()>128_000{return None;}
    let raw=fs::read_to_string(path).ok()?;
    let mut lines=raw.lines();
    let has_next=lines.next()?.strip_prefix("VEYRA1\t")?=="1";
    let mut entries=Vec::new();
    for line in lines.take(100) {
        let parts:Vec<_>=line.split('\t').collect();
        if parts.len()!=4 || !["4K","HD"].contains(&parts[3]) || parts[0].is_empty(){continue;}
        let Ok(url)=Url::parse(parts[1]) else{continue;};
        if !allowed(&url){continue;}
        let thumb=Url::parse(parts[2]).ok().filter(allowed).map(|u|u.to_string());
        entries.push(Entry{title:parts[0].to_owned(),url:url.to_string(),thumb,quality:parts[3].to_owned()});
    }
    (!entries.is_empty()).then_some(Batch{entries,has_next,cached:true})
}
fn fresh(path:&Path,age:Duration)->bool {
    fs::metadata(path).and_then(|m|m.modified()).ok().and_then(|t|t.elapsed().ok()).is_some_and(|t|t<age)
}
fn page_has_next(doc:&str,category:usize,page:usize,count:usize)->bool {
    if page>=MAX_PAGES{return false;}
    let wanted=Url::parse(&page_url(category,page+1)).unwrap();
    let decoded_path=|s:&str|s.replace("%3A",":").replace("%3a",":").trim_end_matches('/').to_owned();
    let base=Url::parse(&page_url(category,page)).unwrap();
    anchors(doc).iter().any(|(tag,_)|
        attr(tag,"href").and_then(|v|resolve(&base,&v)).is_some_and(|u|decoded_path(u.path())==decoded_path(wanted.path()))
    ) || count>=60
}
pub fn catalog_page(dir:&Path,category:usize,page:usize,force:bool)->Result<Batch,String>{
    if !(1..=MAX_PAGES).contains(&page){return Ok(Batch{entries:vec![],has_next:false,cached:false});}
    if !force && page>1 && fresh(&page_path(dir,category,page),Duration::from_secs(86400)) {
        if let Some(mut cached)=cached_page(dir,category,page){cached.cached=false;return Ok(cached);}
    }
    let result=html(&page_url(category,page)).and_then(|doc|{
        let entries=parse_catalog(&doc);
        if entries.is_empty() && page==1{return Err("No wallpaper entries found; the site's catalog may have changed.".into());}
        let has_next=!entries.is_empty()&&page_has_next(&doc,category,page,entries.len());
        let batch=Batch{entries,has_next,cached:false};
        if !batch.entries.is_empty(){write_batch(dir,category,page,&batch);}
        win::log(&format!("Explore category {category}, page {page}: {} wallpapers",batch.entries.len()));
        Ok(batch)
    });
    match result {Ok(b)=>Ok(b),Err(e)=>cached_page(dir,category,page).ok_or(e)}
}
fn thumb_path(dir:&Path,url:&str)->PathBuf {
    let mut hasher=std::collections::hash_map::DefaultHasher::new();url.hash(&mut hasher);
    dir.join("ExploreCache").join("thumbs").join(format!("{:016x}.img",hasher.finish()))
}
/// Cap compressed disk thumbnails without retaining thousands of GPU textures.
pub fn prune_cache(dir:&Path) {
    prune_folder(&dir.join("ExploreCache").join("thumbs"),"img",256*1024*1024);
    prune_folder(&dir.join("ExploreCache").join("library-thumbs"),"png",64*1024*1024);
}
fn prune_folder(root:&Path,extension:&str,cap:u64) {
    let Ok(files)=fs::read_dir(root) else {return;};
    let mut items:Vec<_>=files.filter_map(Result::ok).filter_map(|e|{
        let m=e.metadata().ok()?; if !m.is_file() || e.path().extension()?.to_str()?!=extension{return None;}
        Some((m.modified().unwrap_or(std::time::UNIX_EPOCH),m.len(),e.path()))
    }).collect();
    let mut size: u64=items.iter().map(|x|x.1).sum();
    items.sort_by_key(|x|x.0);
    for (_,len,path) in items {if size<=cap{break;}if fs::remove_file(path).is_ok(){size=size.saturating_sub(len);}}
}
/// Source fidelity is independent from the display/render quality preference.
pub fn prefer_4k(entry: &Entry, best_source: bool) -> bool {
    best_source && entry.quality == "4K"
}
pub struct Downloaded {
    pub wallpaper: Wallpaper,
    pub source: &'static str,
    pub bytes: u64,
}
#[derive(Clone, Debug)]
pub struct Source {
    url: Url,
    pub tier: &'static str,
    pub size: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Progress {
    pub received: u64,
    pub total: Option<u64>,
    pub tier: &'static str,
    pub bytes_per_second: f64,
}
fn published_size(text: &str) -> Option<String> {
    let tokens: Vec<_> = text.split_whitespace().collect();
    for (i, token) in tokens.iter().enumerate() {
        let token = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.');
        let n = token.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        let unit = if n.len() < token.len() { &token[n.len()..] } else { tokens.get(i+1).copied().unwrap_or("").trim_matches(|c: char| !c.is_ascii_alphabetic()) };
        if n.parse::<f64>().is_ok_and(|v| v.is_finite() && v > 0.0) && ["kb","mb","gb","kib","mib","gib"].iter().any(|u| unit.eq_ignore_ascii_case(u)) {
            return Some(format!("{} {}", n, unit.to_uppercase()));
        }
    }
    None
}
fn parse_sources(doc: &str, base: &Url) -> Vec<Source> {
    let mut list = Vec::new();
    for (tag, body) in anchors(doc) {
        let text = plain(body).to_ascii_lowercase();
        if !(text.contains("mp4") || text.contains("1920x1080") || text.contains("3840x2160")) { continue; }
        let tier = if text.contains("4k wallpaper") { "4K" } else if text.contains("hd wallpaper") { "HD" } else { continue; };
        if let Some(url) = attr(tag, "href").and_then(|v| resolve(base, &v)) {
            if !list.iter().any(|s: &Source| s.tier == tier) {
                list.push(Source { url, tier, size: published_size(&text) });
            }
        }
    }
    list
}
pub fn sources(entry: &Entry) -> Result<Vec<Source>, String> {
    let doc = html(&entry.url)?;
    let base = Url::parse(&entry.url).map_err(|e| e.to_string())?;
    let list = parse_sources(&doc, &base);
    if list.is_empty() { Err("This wallpaper does not publish an HD or 4K download.".into()) } else { Ok(list) }
}
/// Resolve the provider's published HD/4K download links, never scrape the preview player.
pub fn download(entry: &Entry, best_source: bool, dir: &Path, cached: Option<Vec<Source>>, mut progress: impl FnMut(Progress)) -> Result<Downloaded, String> {
    let list = match cached { Some(s) => s, None => sources(entry)? };
    let preferred = if best_source { "4K" } else { "HD" };
    let source = list.iter().find(|s| s.tier == preferred).or_else(|| list.first()).ok_or("No download source.")?;
    let tier = source.tier;
    let url = &source.url;
    let folder = dir.join("Wallpapers");
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let name: String = entry.title.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).take(80).collect();
    let name = name.trim().trim_end_matches('.');
    let end = folder.join(format!("{name} - {tier}.mp4"));
    if end.is_file() { let bytes = fs::metadata(&end).map_err(|e| e.to_string())?.len(); return Ok(Downloaded { wallpaper: Wallpaper::File(end), source: tier, bytes }); }
    let mut res = request(url.as_str())?;
    if !res.content_type.starts_with("video/mp4") && !res.content_type.starts_with("application/octet-stream") {
        return Err("The provider did not return a downloadable MP4.".into());
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let temp = folder.join(format!(".veyra-{stamp}.part"));
    let limit = 200 * 1024 * 1024u64;
    let total = res.length;
    if total.is_some_and(|n| n > limit) { return Err("Wallpaper exceeds the 200 MB download limit.".into()); }
    progress(Progress { received: 0, total, tier, bytes_per_second: 0.0 });
    let result = (|| -> Result<u64, String> {
        let mut initial = [0u8; 12];
        res.read_exact(&mut initial).map_err(|e| e.to_string())?;
        if &initial[4..8] != b"ftyp" {return Err("Downloaded file is not an MP4.".into());}
        let mut file = File::create_new(&temp).map_err(|e| e.to_string())?;
        file.write_all(&initial).map_err(|e| e.to_string())?;
        let start = std::time::Instant::now();
        let mut last = start;
        let mut n = initial.len() as u64;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let count = res.read(&mut buf).map_err(|e| e.to_string())?;
            if count == 0 { break; }
            n += count as u64;
            if n > limit { return Err("Wallpaper exceeds the 200 MB download limit.".into()); }
            file.write_all(&buf[..count]).map_err(|e| e.to_string())?;
            if last.elapsed().as_millis() >= 180 {
                progress(Progress { received: n, total, tier, bytes_per_second: n as f64 / start.elapsed().as_secs_f64().max(0.01) });
                last = std::time::Instant::now();
            }
        }
        if total.is_some_and(|expected| expected != n) { return Err("Incomplete wallpaper download. Please retry.".into()); }
        file.flush().map_err(|e| e.to_string())?;
        drop(file);
        fs::rename(&temp, &end).map_err(|e| e.to_string())?;
        Ok(n)
    })();
    if result.is_err() { let _ = fs::remove_file(&temp); }
    let bytes = result?;
    Ok(Downloaded { wallpaper: Wallpaper::File(end), source: tier, bytes })
}
pub fn thumbnail(dir:&Path,entry: &Entry, max_width:u32) -> Result<Frame, String> {
    let src=entry.thumb.as_ref().ok_or("No thumbnail supplied")?;
    let path=thumb_path(dir,src);
    let cached=fs::metadata(&path).ok().filter(|m|m.len()<=2_000_000).and_then(|_|fs::read(&path).ok());
    let downloaded=cached.is_none();
    let buffer=match cached {Some(b)=>b,None=>bytes(src,2_000_000)?};
    let mut reader=image::ImageReader::new(std::io::Cursor::new(&buffer)).with_guessed_format().map_err(|e|e.to_string())?;
    let mut limits=image::Limits::default(); limits.max_image_width=Some(4096); limits.max_image_height=Some(4096); limits.max_alloc=Some(40_000_000); reader.limits(limits);
    let decoded = match reader.decode() {Ok(i)=>i,Err(e)=>{if !downloaded{let _=fs::remove_file(&path);}return Err(e.to_string());}};
    if downloaded {
        if fs::create_dir_all(path.parent().unwrap()).is_ok() {let _=fs::write(&path,&buffer);}
    }
    // Keep uploaded thumbnail detail; never enlarge a low-resolution source.
    let max_width=max_width.clamp(320,640);
    let max_height=(max_width*9/16).max(1);
    let image = if decoded.width() > max_width || decoded.height() > max_height {
        decoded.resize(max_width, max_height, image::imageops::FilterType::Lanczos3)
    } else { decoded };
    Ok(Frame::from_image(image))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn respects_source_and_render_resolution() {
        let mut entry=Entry{title:"test".into(),url:HOME.into(),thumb:None,quality:"4K".into()};
        assert!(!prefer_4k(&entry, false));
        assert!(prefer_4k(&entry, true));
        entry.quality = "HD".into();
        assert!(!prefer_4k(&entry, true));
    }
    #[test] fn parses_cards_not_menu() {
        let x=parse_catalog(r#"<a href='/4k'>4K Wallpapers</a><a href='/river' title='Quiet River'><img data-src='/media/river.jpg' alt='Quiet River'><span>4K</span></a><a href='https://evil.example/x'><img src='/x.jpg'>4K</a>"#);
        // Navigation is filtered below by requiring artwork or a meaningful title.
        assert!(x.iter().any(|e| e.title=="Quiet River"&&e.thumb.is_some()));assert!(!x.iter().any(|e| e.url.contains("evil")));
    }
}
