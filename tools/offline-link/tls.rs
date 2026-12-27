#![no_std]
#![allow(non_snake_case)]
use core::{ffi::c_void,ptr::addr_of};
#[no_mangle] pub extern "system" fn _DllMainCRTStartup(_:isize,reason:u32,_:*mut c_void)->i32{if reason==1{unsafe{stillwave_run_initializers()}};1}
#[no_mangle] pub static _fltused:i32=0;
#[no_mangle] pub static mut _tls_index:u32=0;
#[used] #[link_section=".tls"] static mut TLS_START:u8=0;
#[used] #[link_section=".tls$ZZZ"] static mut TLS_END:u8=0;
type Callback=unsafe extern "system" fn(*mut c_void,u32,*mut c_void);
#[used] #[link_section=".CRT$XLA"] static TLS_CB_START:Option<Callback>=None;
#[used] #[link_section=".CRT$XLZ"] static TLS_CB_END:Option<Callback>=None;
#[repr(C)] pub struct Tls {start:*const u8,end:*const u8,index:*const u32,callbacks:*const Option<Callback>,zero:u32,flags:u32}
unsafe impl Sync for Tls {}
#[used] #[no_mangle] #[link_section=".rdata$T"]
pub static _tls_used:Tls=Tls{start:addr_of!(TLS_START),end:addr_of!(TLS_END),index:addr_of!(_tls_index),callbacks:unsafe{addr_of!(TLS_CB_START).add(1)},zero:0,flags:0};
extern "C" { #[link_name="??1type_info@@UEAA@XZ"] fn destroy_type_info(p:*mut c_void); fn free(p:*mut c_void);}
unsafe extern "C" fn delete_type_info(p:*mut c_void,flags:u32)->*mut c_void {destroy_type_info(p);if flags&1!=0{free(p)};p}
#[used] #[export_name="??_7type_info@@6B@"] static TYPE_INFO_VTABLE:[unsafe extern "C" fn(*mut c_void,u32)->*mut c_void;1]=[delete_type_info];



type Initializer=unsafe extern "C" fn();
#[used] #[link_section=".CRT$XCA"] static INIT_BEGIN:Option<Initializer>=None;
#[used] #[link_section=".CRT$XCZ"] static INIT_END:Option<Initializer>=None;
#[no_mangle] pub unsafe extern "C" fn stillwave_run_initializers(){
    let step=core::mem::size_of::<Option<Initializer>>();
    let mut address=addr_of!(INIT_BEGIN) as usize+step;
    let end=addr_of!(INIT_END) as usize;
    while address<end{
        if let Some(init)=core::ptr::read_volatile(address as *const Option<Initializer>){init();}
        address+=step;
    }
}
