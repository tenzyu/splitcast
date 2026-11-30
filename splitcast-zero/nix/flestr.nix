{
  lib,
  rustPlatform,
  fetchgit,
  cmake,
  nasm,
  pkg-config,
}: let
  dependency = (builtins.fromTOML (builtins.readFile ../domains/encoding/flestr-adapter/Cargo.toml)).dependencies.flestr;
in
  rustPlatform.buildRustPackage {
    pname = "flestr";
    version = "0.1.0-${builtins.substring 0 7 dependency.rev}";
    src = fetchgit {
      url = dependency.git;
      rev = dependency.rev;
      hash = "sha256-Kr5KrJR/9Huwxb0ufOOZhQYw8Lo/10EpDjXJADonH0g=";
    };
    cargoHash = "sha256-i9JaiTqavl+dwVAcy8ErCCuziCNc5w479YqzSDMJuz8=";
    nativeBuildInputs = [cmake nasm pkg-config];
    buildNoDefaultFeatures = true;
    cargoBuildFlags = ["--locked" "-p" "flestr-cli" "--bin" "flestr-sender" "--bin" "flestr-receiver"];
    # Upstream CLI integration is separately exercised by zero-encoding CI.
    # No host networking or hardware test in the Nix sandbox.
    doCheck = false;
    doInstallCheck = true;
    installCheckPhase = ''
      runHook preInstallCheck
      "$out/bin/flestr-sender" --help >/dev/null
      "$out/bin/flestr-receiver" --help >/dev/null
      runHook postInstallCheck
    '';
    meta = {
      description = "Pinned upstream flestr CLI for the Splitcast Zero diagnostic";
      mainProgram = "flestr-receiver";
      platforms = lib.platforms.linux;
    };
  }
