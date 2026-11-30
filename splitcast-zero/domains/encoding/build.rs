use std::{env, path::PathBuf, process::Command};

fn run(command: &mut Command) {
    let status = command.status().expect("launch native build tool");
    assert!(status.success(), "native build failed: {command:?}");
}

fn main() {
    assert_eq!(env::var("TARGET").unwrap(), env::var("HOST").unwrap(),
        "this PoC requires a native Linux build");
    assert_eq!(env::var("CARGO_CFG_TARGET_OS").unwrap(), "linux");
    let source = PathBuf::from("../capture/obs-native");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let object = out.join("transport.o");
    let archive = out.join("libzc_transport.a");
    for name in ["transport.c", "transport.h"] {
        println!("cargo:rerun-if-changed={}", source.join(name).display());
    }
    for name in ["CC", "AR"] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    run(Command::new(env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args(["-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-c"])
        .arg(source.join("transport.c")).arg("-o").arg(&object));
    run(Command::new(env::var_os("AR").unwrap_or_else(|| "ar".into()))
        .arg("crs").arg(&archive).arg(&object));
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=zc_transport");
}
