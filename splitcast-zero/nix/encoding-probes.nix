{
  lib,
  rustPlatform,
  pkg-config,
  jq,
  makeWrapper,
  libva,
  libdrm,
  libvpl,
  ffmpeg,
  openssh,
}: let
  domain = ../domains/encoding;
  adapter = domain + "/flestr-adapter";
  transport = ../domains/capture/obs-native;
in
  rustPlatform.buildRustPackage {
    pname = "splitcast-zero-encoding-probes";
    version = "0.1.0";
    src = lib.fileset.toSource {
      root = ../domains;
      fileset = lib.fileset.unions [
        (domain + "/Cargo.toml")
        (domain + "/Cargo.lock")
        (domain + "/build.rs")
        (domain + "/av_abi.c")
        (domain + "/va_abi.c")
        (domain + "/src")
        (adapter + "/Cargo.toml")
        (adapter + "/Cargo.lock")
        (adapter + "/src")
        (transport + "/transport.c")
        (transport + "/transport.h")
      ];
    };
    cargoRoot = "encoding/flestr-adapter";
    cargoHash = "sha256-3OZSO51Y4BGHANut71i81/VWbRih+KDwW2LjaFbsdsM=";
    nativeBuildInputs = [pkg-config jq makeWrapper];
    buildInputs = [libva libdrm libvpl ffmpeg];
    # Only compile the existing test harness remotely. Hardware remains on
    # the source host; no ignored test is run by the build sandbox.
    auditable = false;
    buildPhase = ''
      runHook preBuild
      cargo test --manifest-path "$cargoRoot/Cargo.toml" --release --locked --offline \
        --lib --no-run --message-format=json-render-diagnostics > cargo-test.jsonl
      jq -er 'select(.reason == "compiler-artifact" and .profile.test == true
        and .target.name == "splitcast_zero_flestr" and .executable != null)
        | .executable' cargo-test.jsonl > probe-executables
      test "$(wc -l < probe-executables)" -eq 1
      runHook postBuild
    '';
    checkPhase = ''
      runHook preCheck
      "$(cat probe-executables)"
      cargo test --manifest-path encoding/Cargo.toml --release --locked --offline --features ffmpeg-probe --lib
      runHook postCheck
    '';
    installPhase = ''
      runHook preInstall
      install -Dm755 "$(cat probe-executables)" "$out/bin/zero-encoding-probes"
      wrapProgram "$out/bin/zero-encoding-probes" \
        --prefix PATH : ${lib.makeBinPath [openssh]} \
        --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath [libva libdrm libvpl]} \
        --suffix LD_LIBRARY_PATH : /run/opengl-driver/lib \
        --set-default LIBVA_DRIVERS_PATH /run/opengl-driver/lib/dri
      runHook postInstall
    '';
    meta = {
      description = "Compiled Splitcast Zero isolated hardware test harness";
      mainProgram = "zero-encoding-probes";
      platforms = ["x86_64-linux"];
    };
  }
