{ stdenv, lib, obs-studio, pkg-config, libglvnd, simde, cargo, rustc }:
stdenv.mkDerivation {
  pname = "splitcast-zero-obs";
  version = "0.1.4";
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [
      ./obs ./tests ./reconcile/Cargo.toml ./reconcile/Cargo.lock ./reconcile/src
      ../../reactive/Cargo.toml ../../reactive/Cargo.lock ../../reactive/src
      ./host-build.sh ./build.sh ./install.sh ./uninstall.sh
      ../../domains/capture/lease/lease_protocol.c
      ../../domains/capture/lease/lease_protocol.h
    ];
  };
  sourceRoot = "source/adapters/obs";
  nativeBuildInputs = [ pkg-config cargo rustc ];
  buildInputs = [ obs-studio libglvnd simde ];
  dontConfigure = true;
  buildPhase = ''
    runHook preBuild
    cargo build --release --locked --offline --manifest-path reconcile/Cargo.toml --target-dir build/rust
    inc=$(pkg-config --variable=includedir libobs)
    test -f "$inc/obs-module.h" || inc="$inc/obs"
    test -f "$inc/obs-module.h"
    $CC -std=c11 -O2 -fPIC -shared -Wall -Wextra -I../../domains/capture/lease -I"$inc" \
      $(pkg-config --cflags libobs egl gl) obs/source.c obs/import_cache.c obs/native_fence.c ../../domains/capture/lease/lease_protocol.c \
      build/rust/release/libsplitcast_zero_obs_reconcile.a -ldl -lpthread -lm -lrt -lutil -o splitcast-zero-obs.so $(pkg-config --libs libobs egl gl) -Wl,-z,defs
    runHook postBuild
  '';
  installPhase = ''
    runHook preInstall
    install -Dm755 splitcast-zero-obs.so "$out/lib/obs-plugins/splitcast-zero-obs.so"
    runHook postInstall
  '';
  doCheck = true;
  checkPhase = ''
    runHook preCheck
    bash tests/run.sh
    runHook postCheck
  '';
}
