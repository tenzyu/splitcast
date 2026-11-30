fn main() {
    for path in ["transport.c", "transport.h", "lease_broker.c", "lease_broker.h"] {
        println!("cargo:rerun-if-changed={path}");
    }
    cc::Build::new().files(["transport.c", "lease_broker.c"]).flag("-pthread").warnings(true).compile("zc_transport");
    println!("cargo:rustc-link-lib=pthread");
}
