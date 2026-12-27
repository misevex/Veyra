#![no_std]
#![allow(non_snake_case)]

extern "C" {
    fn _configure_narrow_argv(mode:i32)->i32;
    fn _initialize_narrow_environment()->i32;
    fn __p___argc()->*mut i32;
    fn __p___argv()->*mut *mut *mut u8;
    fn main(argc:i32,argv:*mut *mut u8)->i32;
    fn exit(code:i32)->!;
    fn stillwave_run_initializers();
}
extern "system" { fn ExitProcess(code:u32)->!; }
#[no_mangle]
pub unsafe extern "C" fn mainCRTStartup()->! {
    if _configure_narrow_argv(1)!=0 || _initialize_narrow_environment()!=0 {ExitProcess(1);}
    stillwave_run_initializers();
    exit(main(*__p___argc(),*__p___argv()))
}
#[no_mangle]
pub unsafe extern "C" fn WinMainCRTStartup()->! {mainCRTStartup()}




