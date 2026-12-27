use std::{
    env, fs,
    path::{Path, PathBuf},
};
fn word(v: &mut Vec<u8>, n: u16) {
    v.extend(n.to_le_bytes());
}
fn dword(v: &mut Vec<u8>, n: u32) {
    v.extend(n.to_le_bytes());
}
fn resource(v: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    dword(v, data.len() as u32);
    dword(v, 32);
    word(v, 0xffff);
    word(v, kind);
    word(v, 0xffff);
    word(v, id);
    dword(v, 0);
    word(v, if kind == 0 { 0 } else { 0x1030 });
    word(v, if kind == 0 { 0 } else { 0x409 });
    dword(v, 0);
    dword(v, 0);
    v.extend(data);
    while v.len() % 4 != 0 {
        v.push(0)
    }
}
fn build_resources(out: &Path) {
    let mut res = Vec::new();
    resource(&mut res, 0, 0, &[]);
    let manifest = fs::read("assets/veyra.manifest").expect("read manifest");
    resource(&mut res, 24, 1, &manifest);
    let ico = fs::read("assets/Veyra-Mono.ico").expect("read icon");
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    let mut group = ico[..6].to_vec();
    for i in 0..count {
        let start = 6 + i as usize * 16;
        let size = u32::from_le_bytes(ico[start + 8..start + 12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(ico[start + 12..start + 16].try_into().unwrap()) as usize;
        resource(&mut res, 3, i + 1, &ico[offset..offset + size]);
        group.extend(&ico[start..start + 12]);
        word(&mut group, i + 1);
    }
    resource(&mut res, 14, 1, &group);
    fs::write(out, &res).expect("write resources");
}
fn main() {
    println!("cargo:rerun-if-changed=assets/Veyra-Mono.ico");
    println!("cargo:rerun-if-changed=assets/veyra.manifest");
    println!("cargo:rerun-if-env-changed=STILLWAVE_OFFLINE_LINK");
    println!("cargo:rerun-if-changed=tools/offline-link/startup.rs");
    println!("cargo:rerun-if-changed=tools/offline-link/tls.rs");
    println!("cargo:rerun-if-changed=tools/offline-link/imports.js");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        if env::var_os("STILLWAVE_OFFLINE_LINK").is_some() {
            let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("veyra.res");
            build_resources(&out);
            println!("cargo:rustc-link-arg={}", out.display());
        } else {
            winresource::WindowsResource::new()
                .set_icon("assets/Veyra-Mono.ico")
                .set_manifest_file("assets/veyra.manifest")
                .compile()
                .expect(
                    "Windows resource compiler is required for the desktop compatibility manifest",
                );
        }
    }
}
