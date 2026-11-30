fn main() {
    for path in ["../lease/lease_protocol.c", "../lease/lease_protocol.h", "../lease/lease_broker.c", "../lease/lease_broker.h"] {
        println!("cargo:rerun-if-changed={path}");
    }
    cc::Build::new().files(["../lease/lease_protocol.c", "../lease/lease_broker.c"]).flag("-pthread").warnings(true).compile("zc_transport");
    println!("cargo:rustc-link-lib=pthread");
}
