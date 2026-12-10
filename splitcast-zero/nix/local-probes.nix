{ lib, rustPlatform, pkg-config, libva, libdrm, ffmpeg, probeKind ? "encoding" }:
let
  lease = ../domains/capture/lease;
  encoding = ../domains/encoding;
  rustSources = dir: [ (dir + "/Cargo.toml") (dir + "/Cargo.lock") (dir + "/src") (dir + "/build.rs") ];
  leaseSources = rustSources lease ++ [ (lease + "/lease_protocol.c") (lease + "/lease_protocol.h") ];
  isEncoding = probeKind == "encoding";
in rustPlatform.buildRustPackage {
  pname = "splitcast-zero-${probeKind}";
  version = "0.1.0";
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions (leaseSources ++ lib.optionals isEncoding (rustSources encoding ++ [ ../reactive/Cargo.toml ../reactive/Cargo.lock ../reactive/src (encoding + "/va_abi.c") (encoding + "/av_abi.c") ]));
  };
  cargoRoot = if isEncoding then "domains/encoding" else "domains/capture/lease";
  buildAndTestSubdir = if isEncoding then "domains/encoding" else "domains/capture/lease";
  cargoLock.lockFile = if isEncoding then encoding + "/Cargo.lock" else lease + "/Cargo.lock";
  nativeBuildInputs = lib.optionals isEncoding [ pkg-config ];
  buildInputs = lib.optionals isEncoding [ libva libdrm ffmpeg ];
  buildFeatures = lib.optionals isEncoding [ "ffmpeg-probe" ];
  meta.mainProgram = if isEncoding then "vpp-probe" else "probe";
}
