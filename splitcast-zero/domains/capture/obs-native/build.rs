fn main() {
    println!("cargo:rerun-if-changed=transport.c");
    println!("cargo:rerun-if-changed=transport.h");
    cc::Build::new().file("transport.c").warnings(true).compile("zc_transport");
}
