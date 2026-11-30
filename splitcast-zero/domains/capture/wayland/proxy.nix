{ lib, rustPlatform }:
rustPlatform.buildRustPackage {
  pname = "splitcast-zero-obs-proxy";
  version = "0.1.2";
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      (./. + "/Cargo.toml") (./. + "/Cargo.lock")
      (./. + "/build.rs") (./. + "/src")
      ../lease/lease_protocol.c ../lease/lease_protocol.h
      ../lease/lease_broker.c ../lease/lease_broker.h
    ];
  };
  cargoRoot = "wayland";
  buildAndTestSubdir = "wayland";
  cargoLock = {
    lockFile = ./Cargo.lock;
    allowBuiltinFetchGit = true;
  };
  cargoBuildFlags = [ "--bin" "zc-obs-proxy" ];
  meta = {
    description = "Splitcast Zero retained DMA-BUF capture proxy";
    mainProgram = "zc-obs-proxy";
    platforms = lib.platforms.linux;
  };
}
