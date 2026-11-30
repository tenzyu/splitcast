{ lib, rustPlatform }:
rustPlatform.buildRustPackage {
  pname = "splitcast-zero-obs-proxy";
  version = "0.1.0";
  src = lib.cleanSource ./.;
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
