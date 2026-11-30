{ stdenv, lib, obs-studio, pkg-config, libglvnd, simde }:
stdenv.mkDerivation {
  pname = "splitcast-zero-obs";
  version = "0.1.0";
  src = lib.cleanSource ./.;
  nativeBuildInputs = [ pkg-config ];
  buildInputs = [ obs-studio libglvnd simde ];
  dontConfigure = true;
  buildPhase = ''
    runHook preBuild
    inc=$(pkg-config --variable=includedir libobs)
    test -f "$inc/obs-module.h" || inc="$inc/obs"
    test -f "$inc/obs-module.h"
    $CC -std=c11 -O2 -fPIC -shared -Wall -Wextra -I. -I"$inc" \
      $(pkg-config --cflags libobs egl gl) obs/source.c obs/import_cache.c obs/native_fence.c transport.c \
      -o splitcast-zero-obs.so $(pkg-config --libs libobs egl gl) -Wl,-z,defs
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
