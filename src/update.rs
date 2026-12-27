//! GitHub Releases updater. Never installs without user action; verifies the release asset digest.
use std::{collections::BTreeMap, ffi::c_void, fs, io, path::PathBuf, ptr::{null, null_mut}};
use url::Url;
use windows_sys::Win32::Security::Cryptography::{BCryptOpenAlgorithmProvider, BCryptHash, BCryptCloseAlgorithmProvider};

pub const REPO: &str = "misevex/Veyra";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
#[derive(Clone, Debug)]
pub struct Release { pub version: String, pub notes: String, pub url: String, pub digest: String, pub size: u64 }
fn wide(s: &str) -> Vec<u16> {s.encode_utf16().chain(Some(0)).collect()}
type Internet = *mut c_void;
#[link(name="wininet")]
extern "system" {
    fn InternetOpenW(agent:*const u16, access:u32, proxy:*const u16, bypass:*const u16, flags:u32)->Internet;
    fn InternetOpenUrlW(session:Internet,url:*const u16,headers:*const u16,len:u32,flags:u32,context:usize)->Internet;
    fn InternetSetOptionW(handle:Internet,option:u32,buffer:*const c_void,len:u32)->i32;
    fn HttpQueryInfoW(handle:Internet,level:u32,buffer:*mut c_void,len:*mut u32,index:*mut u32)->i32;
    fn InternetReadFile(handle:Internet,buffer:*mut c_void,len:u32,read:*mut u32)->i32;
    fn InternetCloseHandle(handle:Internet)->i32;
}
struct Net(Internet);
impl Drop for Net {fn drop(&mut self){if !self.0.is_null(){unsafe{InternetCloseHandle(self.0);}}}}
fn trusted(url:&Url)->bool {url.scheme()=="https" && url.username().is_empty() && url.password().is_none() && url.port().is_none() && matches!(url.host_str(),Some("api.github.com"|"github.com"|"release-assets.githubusercontent.com"|"objects.githubusercontent.com"))}
fn fetch(address:&str,limit:usize, mut progress:impl FnMut(usize))->Result<Vec<u8>,String>{
    let mut url=Url::parse(address).map_err(|e|e.to_string())?;
    let session=Net(unsafe{InternetOpenW(wide(concat!("Veyra/",env!("CARGO_PKG_VERSION"))).as_ptr(),0,null(),null(),0)});
    if session.0.is_null(){return Err(io::Error::last_os_error().to_string())}
    for (opt,value) in [(2,8000u32),(5,15000),(6,15000)] {unsafe{InternetSetOptionW(session.0,opt,(&value as *const u32).cast(),4);}}
    for _ in 0..6 {
        if !trusted(&url){return Err("Untrusted GitHub redirect".into())}
        let headers=wide(if url.host_str()==Some("api.github.com") {"Accept: application/vnd.github+json\r\n"} else {"Accept: application/octet-stream\r\n"});
        let req=Net(unsafe{InternetOpenUrlW(session.0,wide(url.as_str()).as_ptr(),headers.as_ptr(),(headers.len()-1) as u32,0x802c0200,0)});
        if req.0.is_null(){return Err(io::Error::last_os_error().to_string())}
        let mut status=0u32;let mut n=4;
        if unsafe{HttpQueryInfoW(req.0,19|0x20000000,(&mut status as *mut u32).cast(),&mut n,null_mut())}==0{return Err("Could not read GitHub response".into())}
        if (300..400).contains(&status){let mut b=[0u16;8192];let mut n=(b.len()*2) as u32;if unsafe{HttpQueryInfoW(req.0,33,b.as_mut_ptr().cast(),&mut n,null_mut())}==0{return Err("Missing GitHub redirect".into())} url=url.join(&String::from_utf16_lossy(&b[..(n as usize/2).min(b.len())]).trim_end_matches('\0')).map_err(|e|e.to_string())?;continue;}
        if status==404{return Err("No public release published yet".into())} if status!=200{return Err(format!("GitHub returned HTTP {status}"))}
        let mut data=Vec::new(); let mut b=[0u8;65536];loop {let mut n=0;if unsafe{InternetReadFile(req.0,b.as_mut_ptr().cast(),b.len() as u32,&mut n)}==0{return Err(io::Error::last_os_error().to_string())}if n==0{break}if data.len()+n as usize>limit{return Err("GitHub response exceeds size limit".into())}data.extend_from_slice(&b[..n as usize]);progress(data.len());} return Ok(data)
    }Err("Too many GitHub redirects".into())
}
// Small bounded JSON decoder, to avoid adding an uncached runtime dependency.
#[derive(Debug)] enum J {Str(String), Num(u64), Bool(bool), Obj(BTreeMap<String,J>), Arr(Vec<J>), Null}
impl J {fn get(&self,k:&str)->Option<&J>{if let J::Obj(o)=self{o.get(k)}else{None}} fn str(&self)->Option<&str>{if let J::Str(s)=self{Some(s)}else{None}} fn num(&self)->Option<u64>{if let J::Num(n)=self{Some(*n)}else{None}}}
struct Parser<'a>{s:&'a [u8],i:usize}
impl<'a> Parser<'a>{
    fn ws(&mut self){while self.s.get(self.i).is_some_and(|c|c.is_ascii_whitespace()){self.i+=1}}
    fn eat(&mut self,c:u8)->bool{self.ws();if self.s.get(self.i)==Some(&c){self.i+=1;true}else{false}}
    fn string(&mut self)->Result<String,String>{if !self.eat(b'"'){return Err("Expected JSON string".into())}let mut out=Vec::new();loop{let c=*self.s.get(self.i).ok_or("Truncated JSON string")?;self.i+=1;match c{b'"'=>return String::from_utf8(out).map_err(|e|e.to_string()),b'\\'=>{let c=*self.s.get(self.i).ok_or("Truncated JSON escape")?;self.i+=1;match c{b'"'|b'\\'|b'/'=>out.push(c),b'n'=>out.push(b'\n'),b'r'=>out.push(b'\r'),b't'=>out.push(b'\t'),b'b'=>out.push(8),b'f'=>out.push(12),b'u'=>{let hex=self.s.get(self.i..self.i+4).ok_or("Bad Unicode escape")?;let n=u16::from_str_radix(std::str::from_utf8(hex).map_err(|_|"Bad Unicode")?,16).map_err(|_|"Bad Unicode")?;self.i+=4;let ch=char::from_u32(n as u32).unwrap_or('\u{fffd}');let mut b=[0;4];out.extend_from_slice(ch.encode_utf8(&mut b).as_bytes());},_=>return Err("Invalid JSON escape".into())}},0..=31=>return Err("Invalid JSON string".into()),_=>out.push(c)}}}
    fn value(&mut self,depth:u32)->Result<J,String>{if depth>40{return Err("JSON nesting too deep".into())}self.ws();match self.s.get(self.i).copied(){Some(b'"')=>Ok(J::Str(self.string()?)),Some(b'{')=>{self.i+=1;let mut o=BTreeMap::new();if self.eat(b'}'){return Ok(J::Obj(o))}loop{let k=self.string()?;if !self.eat(b':'){return Err("Invalid JSON object".into())}o.insert(k,self.value(depth+1)?);if self.eat(b'}'){return Ok(J::Obj(o))}if !self.eat(b','){return Err("Invalid JSON object".into())}}},Some(b'[')=>{self.i+=1;let mut a=Vec::new();if self.eat(b']'){return Ok(J::Arr(a))}loop{a.push(self.value(depth+1)?);if self.eat(b']'){return Ok(J::Arr(a))}if !self.eat(b','){return Err("Invalid JSON array".into())}}},Some(b't') if self.s.get(self.i..self.i+4)==Some(b"true")=>{self.i+=4;Ok(J::Bool(true))},Some(b'f') if self.s.get(self.i..self.i+5)==Some(b"false")=>{self.i+=5;Ok(J::Bool(false))},Some(b'n') if self.s.get(self.i..self.i+4)==Some(b"null")=>{self.i+=4;Ok(J::Null)},Some(b'0'..=b'9')|Some(b'-')=>{let start=self.i;while self.s.get(self.i).is_some_and(|c|c.is_ascii_digit()||matches!(c,b'-'|b'+'|b'e'|b'E'|b'.')){self.i+=1}Ok(std::str::from_utf8(&self.s[start..self.i]).ok().and_then(|v|v.parse().ok()).map(J::Num).unwrap_or(J::Null))},_=>Err("Invalid JSON".into())}}
}
fn semver(v:&str)->Option<[u32;3]>{let v=v.strip_prefix('v').unwrap_or(v);let parts=v.split('.').collect::<Vec<_>>();if parts.len()!=3||parts.iter().any(|p|p.is_empty()||!p.bytes().all(|c|c.is_ascii_digit())){return None}Some([parts[0].parse().ok()?,parts[1].parse().ok()?,parts[2].parse().ok()?])}
fn release(data:&[u8])->Result<Option<Release>,String>{
    let root=Parser{s:data,i:0}.value(0)?;
    if matches!(root.get("draft"),Some(J::Bool(true)))||matches!(root.get("prerelease"),Some(J::Bool(true))){return Ok(None)}
    let tag=root.get("tag_name").and_then(J::str).ok_or("Missing release tag")?;
    let version=semver(tag).ok_or("Unsupported release version")?;
    if version<=semver(VERSION).unwrap(){return Ok(None)}
    let version=tag.trim_start_matches('v').to_owned();let filename=format!("Veyra-Setup-{version}.exe");
    let Some(J::Arr(assets))=root.get("assets")else{return Err("Release has no assets".into())};
    let asset=assets.iter().find(|a|a.get("name").and_then(J::str)==Some(filename.as_str())).ok_or("Release installer not uploaded")?;
    let url=asset.get("browser_download_url").and_then(J::str).ok_or("Missing installer URL")?.to_owned();
    let expected=format!("https://github.com/{REPO}/releases/download/{tag}/{filename}");
    if !url.eq_ignore_ascii_case(&expected){return Err("Unexpected installer origin".into())}
    let digest=asset.get("digest").and_then(J::str).and_then(|s|s.strip_prefix("sha256:")).filter(|s|s.len()==64&&s.bytes().all(|c|c.is_ascii_hexdigit())).ok_or("GitHub has not supplied an installer SHA-256 digest")?.to_ascii_lowercase();
    let size=asset.get("size").and_then(J::num).filter(|s|*s>0&&*s<=128*1024*1024).ok_or("Invalid installer size")?;
    Ok(Some(Release{version,notes:root.get("body").and_then(J::str).unwrap_or("").chars().take(6000).collect(),url,digest,size}))
}
pub fn check()->Result<Option<Release>,String>{release(&fetch(&format!("https://api.github.com/repos/{REPO}/releases/latest"),2*1024*1024,|_|{})?)}
fn sha256(data:&[u8])->Result<String,String>{unsafe{let mut alg=null_mut();let mut out=[0u8;32];if BCryptOpenAlgorithmProvider(&mut alg,wide("SHA256").as_ptr(),null(),0)<0{return Err("SHA-256 unavailable".into())}let status=BCryptHash(alg,null(),0,data.as_ptr(),data.len() as u32,out.as_mut_ptr(),32);BCryptCloseAlgorithmProvider(alg,0);if status<0{return Err("SHA-256 failed".into())}Ok(out.iter().map(|v|format!("{v:02x}")).collect())}}
pub fn download(release:&Release,progress:impl FnMut(usize))->Result<PathBuf,String>{let data=fetch(&release.url,release.size as usize,progress)?;if data.len() as u64!=release.size||sha256(&data)?!=release.digest{return Err("Installer integrity check failed".into())}let dir=std::env::temp_dir().join(format!("Veyra-update-{}-{}",release.version,std::process::id()));fs::create_dir_all(&dir).map_err(|e|e.to_string())?;let path=dir.join(format!("Veyra-Setup-{}.exe",release.version));fs::write(&path,data).map_err(|e|e.to_string())?;Ok(path)}

pub fn notify(hwnd:isize,version:&str){
    use windows_sys::Win32::UI::{Shell::{Shell_NotifyIconW,NOTIFYICONDATAW,NIM_ADD,NIM_MODIFY,NIM_DELETE,NIF_ICON,NIF_TIP,NIF_INFO,NIIF_INFO},WindowsAndMessaging::{LoadIconW,IDI_APPLICATION}};
    if hwnd==0{return} fn copy(dst:&mut [u16],s:&str){let n=dst.len()-1;for (a,b) in dst.iter_mut().take(n).zip(s.encode_utf16()){*a=b;}}
    let mut n:NOTIFYICONDATAW=unsafe{std::mem::zeroed()};n.cbSize=std::mem::size_of::<NOTIFYICONDATAW>() as u32;n.hWnd=hwnd as _;n.uID=0x56455952;n.uFlags=NIF_ICON|NIF_TIP;n.hIcon=unsafe{LoadIconW(null_mut(),IDI_APPLICATION)};copy(&mut n.szTip,"Veyra update");
    if unsafe{Shell_NotifyIconW(NIM_ADD,&n)}==0{return}n.uFlags=NIF_INFO;n.dwInfoFlags=NIIF_INFO;copy(&mut n.szInfoTitle,"Veyra update available");copy(&mut n.szInfo,&format!("Version {version} is ready. Open Veyra Settings to update."));unsafe{Shell_NotifyIconW(NIM_MODIFY,&n);}
    std::thread::spawn(move||{std::thread::sleep(std::time::Duration::from_secs(18));let mut n:NOTIFYICONDATAW=unsafe{std::mem::zeroed()};n.cbSize=std::mem::size_of::<NOTIFYICONDATAW>() as u32;n.hWnd=hwnd as _;n.uID=0x56455952;unsafe{Shell_NotifyIconW(NIM_DELETE,&n);}});
}

#[cfg(test)] mod tests{use super::*;#[test]fn versions(){assert!(semver("v1.0.10")>semver("1.0.2"));assert_eq!(semver("v1.0.0-beta"),None)}#[test]fn release_metadata(){let digest="a".repeat(64);let json=format!(r#"{{"tag_name":"v2.0.0","draft":false,"prerelease":false,"body":"New\nversion","assets":[{{"name":"Veyra-Setup-2.0.0.exe","size":22,"digest":"sha256:{digest}","browser_download_url":"https://github.com/{REPO}/releases/download/v2.0.0/Veyra-Setup-2.0.0.exe"}}]}}"#);let r=release(json.as_bytes()).unwrap().unwrap();assert_eq!(r.version,"2.0.0");assert_eq!(r.notes,"New\nversion");assert_eq!(r.digest,digest);assert!(release(json.replace("https://github.com/","https://example.com/").as_bytes()).is_err());}#[test]fn digest(){assert_eq!(sha256(b"abc").unwrap(),"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");}}
