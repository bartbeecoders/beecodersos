fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-search={dir}");
    println!("cargo:rerun-if-changed=linker.ld");
    println!("cargo:rerun-if-changed=src/boot.s");

    // OS version and the Pi build number, passed in by pi/Makefile.
    let version = std::env::var("BEECODERS_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let build = std::env::var("BEECODERS_PI_BUILD").unwrap_or_else(|_| "0".into());
    println!("cargo:rustc-env=BEECODERS_VERSION={version}");
    println!("cargo:rustc-env=BEECODERS_PI_BUILD={build}");
    println!("cargo:rerun-if-env-changed=BEECODERS_VERSION");
    println!("cargo:rerun-if-env-changed=BEECODERS_PI_BUILD");
}
