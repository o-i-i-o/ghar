use std::env;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        for library in ["advapi32", "dnsapi", "kernel32"] {
            println!("cargo:rustc-link-lib={library}");
        }
    }
}
