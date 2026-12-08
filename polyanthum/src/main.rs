#![warn(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::shadow_reuse,
    clippy::unwrap_used
)]
#![allow(dead_code)]

use crate::signal::running;

extern crate alloc;

#[macro_use]
extern crate log;

mod args;
mod cfb8;
mod config;
mod http;
mod logger;
mod net;
mod rng;
mod server;
mod signal;

#[global_allocator]
#[cfg(not(miri))]
static ALLOC: ::mimalloc::MiMalloc = ::mimalloc::MiMalloc;

fn main() {
    signal::init();
    let h = logger::init();
    let args = match args::init() {
        Ok(x) => x,
        Err(_) => return,
    };
    let conf = match config::init(args) {
        Ok(x) => x,
        Err(_) => return,
    };
    set_main_thread_priority();

    let server = match server::init(conf) {
        Ok(x) => x,
        Err(e) => {
            error!("failed init server {e}");
            return;
        }
    };
    if !running() {
        return;
    }
    server.run();
    drop(h);
}

fn set_main_thread_priority() {
    let x = unsafe { 50u8.try_into().unwrap_unchecked() };
    let res1 = thread_priority::ThreadPriority::Crossplatform(x).set_for_current();
    if res1.is_ok() {
        return;
    }
    let y = unsafe { 30u8.try_into().unwrap_unchecked() };
    let res2 = thread_priority::ThreadPriority::Crossplatform(y).set_for_current();
    let err = match res2 {
        Ok(_) => return,
        Err(e) => e,
    };
    match err {
        thread_priority::Error::Ffi(x) => {
            error!("failed set thread priority FFI error {x}")
        }
        thread_priority::Error::OS(x) => {
            let y = std::io::Error::last_os_error();
            error!("failed set thread priority OS error {x} {y}")
        }
        thread_priority::Error::Priority(x) => {
            error!("failed set thread priority error {x}")
        }
        _ => (),
    }
}
