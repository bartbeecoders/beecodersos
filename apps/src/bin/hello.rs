//! hello [NAME]: the smallest app.
#![no_std]
#![no_main]

use bee::println;

#[no_mangle]
pub extern "C" fn main() {
    let name = bee::args();
    let name = name.trim();
    println!("Hello, {}! I am an app in the sandbox.", if name.is_empty() { "world" } else { name });
}
