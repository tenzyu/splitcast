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
    let mut objects = vec![object];
    let mut dynamic_libs = Vec::new();
    if env::var_os("CARGO_FEATURE_VAAPI").is_some() {
        println!("cargo:rerun-if-changed=va_abi.c");
        let pkg = |flag: &str| {
            let result = Command::new("pkg-config")
                .args([flag, "libva", "libva-drm", "libdrm"]).output()
                .expect("pkg-config for VAAPI");
            assert!(result.status.success(), "VAAPI development files are required");
            String::from_utf8(result.stdout).unwrap()
        };
        let va = out.join("va_abi.o");
        run(Command::new(env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args(["-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-c"])
            .args(pkg("--cflags").split_whitespace()).arg("va_abi.c")
            .arg("-o").arg(&va));
        objects.push(va);
        for flag in pkg("--libs").split_whitespace() {
            if let Some(path) = flag.strip_prefix("-L") {
                println!("cargo:rustc-link-search=native={path}");
            } else if let Some(lib) = flag.strip_prefix("-l") {
                dynamic_libs.push(lib.to_owned());
            }
        }
    }
    if env::var_os("CARGO_FEATURE_FFMPEG_PROBE").is_some() {
        println!("cargo:rerun-if-changed=av_abi.c");
        let pkg = |flag: &str| {
            let result = Command::new("pkg-config")
                .args([flag, "libavcodec", "libavutil"]).output()
                .expect("pkg-config for FFmpeg");
            assert!(result.status.success(), "FFmpeg development files required");
            String::from_utf8(result.stdout).unwrap()
        };
        let av = out.join("av_abi.o");
        run(Command::new(env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args(["-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-c"])
            .args(pkg("--cflags").split_whitespace()).arg("av_abi.c")
            .arg("-o").arg(&av));
        objects.push(av);
        for flag in pkg("--libs").split_whitespace() {
            if let Some(path) = flag.strip_prefix("-L") {
                println!("cargo:rustc-link-search=native={path}");
            } else if let Some(lib) = flag.strip_prefix("-l") {
                dynamic_libs.push(lib.to_owned());
            }
        }
    }
    run(Command::new(env::var_os("AR").unwrap_or_else(|| "ar".into()))
        .arg("crs").arg(&archive).args(&objects));
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=zc_transport");
    for lib in dynamic_libs { println!("cargo:rustc-link-lib=dylib={lib}"); }
}
