{ lib, rustPlatform }:
rustPlatform.buildRustPackage {
  pname = "splitcast-zero-capture-lease";
  version = (builtins.fromTOML (builtins.readFile ../domains/capture/lease/Cargo.toml)).package.version;
  src = lib.cleanSource ../domains/capture/lease;
  cargoLock.lockFile = ../domains/capture/lease/Cargo.lock;
  doCheck = true;
  meta.mainProgram = "probe";
}
