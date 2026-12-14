{ lib, stdenv, cargo, rustc, writeShellApplication, python3, obs, xorg-server, xkeyboard-config, ffmpeg }:
let
  python = python3.withPackages (ps: [ps.websockets]);
  ffi = stdenv.mkDerivation {
    pname = "splitcast-zero-reactive-ffi";
    version = "0.1.0";
    src = lib.fileset.toSource {
      root = ../..;
      fileset = lib.fileset.unions [
        ../../reactive/Cargo.toml ../../reactive/Cargo.lock ../../reactive/src
        ../../reactive/ffi/Cargo.toml ../../reactive/ffi/Cargo.lock
        ../../reactive/ffi/src ../../reactive/ffi/reactive_ffi.py
        ./production.py ./tests
      ];
    };
    nativeBuildInputs = [ cargo rustc python ];
    dontConfigure = true;
    buildPhase = ''
      runHook preBuild
      cargo build --release --locked --offline --manifest-path reactive/ffi/Cargo.toml
      runHook postBuild
    '';
    doCheck = true;
    checkPhase = ''
      runHook preCheck
      export ZC_REACTIVE_FFI="$PWD/reactive/ffi/target/release/libsplitcast_zero_reactive_ffi.so"
      export PYTHONPATH="$PWD/reactive/ffi"
      python3 -m unittest discover -s adapters/obs-production/tests -p 'test_*.py' -v
      runHook postCheck
    '';
    installPhase = ''
      runHook preInstall
      install -Dm755 reactive/ffi/target/release/libsplitcast_zero_reactive_ffi.so "$out/lib/libsplitcast_zero_reactive_ffi.so"
      install -Dm644 reactive/ffi/reactive_ffi.py "$out/share/reactive_ffi.py"
      runHook postInstall
    '';
  };
in writeShellApplication {
  name = "splitcast-zero-production";
  runtimeInputs = [python obs xorg-server ffmpeg];
  text = ''
    export ZC_XKB_ROOT=${xkeyboard-config}/share/X11/xkb
    export ZC_REACTIVE_FFI=${ffi}/lib/libsplitcast_zero_reactive_ffi.so
    export PYTHONPATH=${ffi}/share
    exec ${python}/bin/python3 ${./production.py} "$@"
  '';
  meta.description = "Isolated reconciled Splitcast Zero OBS composition consumer";
}
