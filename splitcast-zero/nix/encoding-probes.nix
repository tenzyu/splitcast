{ lib, rustPlatform, pkg-config, jq, makeWrapper, libva, libdrm, libvpl, ffmpeg, openssh, python3, iproute2, pipewire, coreutils, captureLauncher ? null, probeKind ? "native-ice" }:
let
  root = ../.;
  lease = ../domains/capture/lease;
  encoding = ../domains/encoding;
  adapter = ../adapters/flestr;
  transport = ../domains/transport;
  scenario = ../scenarios/native-ice;
  evidence = ../domains/evidence;
  captureControl = ../domains/capture/control;
  audio = ../domains/audio;
  obsProduction = ../adapters/obs-production;
  upstream = (builtins.fromTOML (builtins.readFile (adapter + "/Cargo.toml"))).dependencies.flestr;
  receiverRelative = ".local/share/splitcast-zero/flestr-${builtins.substring 0 7 upstream.rev}/bin/flestr-receiver";
  rustSources = dir: [ (dir + "/Cargo.toml") (dir + "/Cargo.lock") (dir + "/src") ];
  leaseSources = rustSources lease ++ [ (lease + "/build.rs") (lease + "/lease_protocol.c") (lease + "/lease_protocol.h") ];
  encodingSources = rustSources encoding ++ [ (encoding + "/build.rs") (encoding + "/av_abi.c") (encoding + "/va_abi.c") ];
  coreSources = rustSources ../reactive ++ rustSources evidence;
  mediaSources = coreSources ++ leaseSources ++ rustSources captureControl ++
    rustSources audio ++ encodingSources ++ rustSources adapter ++ rustSources transport;
  specs = {
    native-ice = {
      cargoRoot = "scenarios/native-ice";
      target = "splitcast_zero_native_ice";
      binary = "zero-native-ice-probes";
      cargoHash = "sha256-dMMzcPlDfKfCYq1MU/57b9JljJf3/vEvplQEYeysxic=";
      sources = mediaSources ++ rustSources obsProduction ++ rustSources scenario ++ [ ../reactive/tests ../reactive/examples ];
      gpu = true;
    };
    encoder = {
      cargoRoot = "adapters/flestr";
      target = "splitcast_zero_flestr";
      binary = "zero-encoder-probes";
      cargoHash = "sha256-ycfSrewfwh8J3l4N59EdXhQLRziITgxSTd1O8CK/EAs=";
      sources = mediaSources;
      gpu = true;
    };
    transport = {
      cargoRoot = "domains/transport";
      target = "splitcast_zero_transport";
      binary = "zero-transport-probes";
      cargoHash = "sha256-BjSd+IvkX9VJPeNTwTRfSKFFlI9uU7NN0W0qkq0fvxE=";
      sources = coreSources ++ rustSources transport;
      gpu = false;
    };
  };
  spec = specs.${probeKind};
in rustPlatform.buildRustPackage {
  pname = "splitcast-zero-${probeKind}-probes";
  version = "0.1.0";
  src = lib.fileset.toSource { inherit root; fileset = lib.fileset.unions spec.sources; };
  inherit (spec) cargoRoot cargoHash;
  nativeBuildInputs = [ jq makeWrapper ] ++ lib.optionals spec.gpu [ pkg-config ];
  buildInputs = lib.optionals spec.gpu [ libva libdrm libvpl ffmpeg ];
  auditable = false;
  buildPhase = ''
    runHook preBuild
    cargo test --manifest-path "$cargoRoot/Cargo.toml" --release --locked --offline \
      --lib --no-run --message-format=json-render-diagnostics > cargo-test.jsonl
    jq -er 'select(.reason == "compiler-artifact" and .profile.test == true
      and .target.name == "${spec.target}" and .executable != null)
      | .executable' cargo-test.jsonl > probe-executables
    test "$(wc -l < probe-executables)" -eq 1
    ${lib.optionalString (probeKind == "native-ice") ''
      cargo build --manifest-path "$cargoRoot/Cargo.toml" --release --locked --offline \
        --bin splitcast-zero --message-format=json-render-diagnostics > cargo-cli.jsonl
      jq -er 'select(.reason == "compiler-artifact" and .target.name == "splitcast-zero"
        and .executable != null) | .executable' cargo-cli.jsonl > cli-executables
      test "$(wc -l < cli-executables)" -eq 1
    ''}
    runHook postBuild
  '';
  checkPhase = ''
    runHook preCheck
    "$(cat probe-executables)"
    ${lib.optionalString (probeKind == "native-ice") ''
      cargo test --manifest-path reactive/Cargo.toml --release --locked --offline
      cargo test --manifest-path domains/capture/control/Cargo.toml --release --locked --offline
      cargo test --manifest-path domains/audio/Cargo.toml --release --locked --offline
      cargo test --manifest-path domains/evidence/Cargo.toml --release --locked --offline
      cargo test --manifest-path adapters/flestr/Cargo.toml --release --locked --offline --lib
      cargo test --manifest-path adapters/obs-production/Cargo.toml --release --locked --offline --lib
      cargo test --manifest-path "$cargoRoot/Cargo.toml" --release --locked --offline --bin splitcast-zero
      "$(cat cli-executables)" --help
      for profile in --diagnostic --product; do
        for mode in "" --local-obs; do
        if env -u ZC_ISOLATED_PROBE "$(cat cli-executables)" run "$profile" --seconds 30 $mode; then
          echo "unguarded physical entry point" >&2
          exit 1
        fi
        done
      done
    ''}
    runHook postCheck
  '';
  installPhase = ''
    runHook preInstall
    ${lib.optionalString (probeKind != "native-ice") ''
    install -Dm755 "$(cat probe-executables)" "$out/bin/${spec.binary}"
    wrapProgram "$out/bin/${spec.binary}" \
      --prefix PATH : ${lib.makeBinPath [openssh]} ${lib.optionalString spec.gpu ''
        --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath [libva libdrm libvpl]} \
        --suffix LD_LIBRARY_PATH : /run/opengl-driver/lib \
        --set-default LIBVA_DRIVERS_PATH /run/opengl-driver/lib/dri''}
    ''}
    ${lib.optionalString (probeKind == "native-ice") ''
      install -Dm755 "$(cat cli-executables)" "$out/bin/splitcast-zero"
      wrapProgram "$out/bin/splitcast-zero" \
        --prefix PATH : ${lib.makeBinPath [openssh python3 captureLauncher iproute2 pipewire coreutils]} \
        --set ZC_PINNED_RECEIVER_RELATIVE ${lib.escapeShellArg receiverRelative} \
        --set-default ZC_REMOTE_TOOL_PATH ${lib.makeBinPath [python3 ffmpeg]} \
        --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath [libva libdrm libvpl]} \
        --suffix LD_LIBRARY_PATH : /run/opengl-driver/lib \
        --set-default LIBVA_DRIVERS_PATH /run/opengl-driver/lib/dri
    ''}
    runHook postInstall
  '';
  meta = {
    description = "Splitcast Zero ${probeKind} diagnostic harness";
    mainProgram = if probeKind == "native-ice" then "splitcast-zero" else spec.binary;
    platforms = ["x86_64-linux"];
  };
}
