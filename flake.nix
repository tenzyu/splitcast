{
  description = "SplitCast experimental Rust-owned capture and remote production";
  inputs.nixpkgs.url = "https://channels.nixos.org/nixos-26.05/nixexprs.tar.xz";

  outputs = {self, nixpkgs}: let
    system = "x86_64-linux";
    pkgs = nixpkgs.legacyPackages.${system};
    splitcast = pkgs.callPackage ./packages/splitcast-rs {};
    zero = (import ./splitcast-zero/nix/overlay.nix) pkgs pkgs;
    studio = pkgs.callPackage ./packages/splitcast-studio {};
    voicevoxPkgs = import nixpkgs {
      inherit system;
      config.allowUnfreePredicate = package: pkgs.lib.getName package == "voicevox-onnxruntime";
    };
    toml = pkgs.formats.toml {};
    example = builtins.fromJSON (builtins.readFile splitcast.example);
    production = toml.generate "splitcast-production.toml" (pkgs.lib.recursiveUpdate example {
      role = "production";
      peer = {ssh_host = "capture-host"; control_port = 17871; remote_control_port = 17870; forward_control_port = 17873;};
    });
  in {
    packages.${system} = {
      default = splitcast;
      inherit splitcast;
      flestr = pkgs.callPackage ./splitcast-zero/nix/flestr.nix {};
      splitcast-zero = pkgs.callPackage ./splitcast-zero/nix/encoding-probes.nix {
        captureLauncher = zero.osu-lazer-capture;
      };
      zero-production = pkgs.callPackage ./splitcast-zero/adapters/obs-production/package.nix { obs = splitcast.obs; };
      zero-encoder-probes = pkgs.callPackage ./splitcast-zero/nix/encoding-probes.nix { probeKind = "encoder"; };
      zero-transport-probes = pkgs.callPackage ./splitcast-zero/nix/encoding-probes.nix { probeKind = "transport"; };
      zero-vpp-probe = pkgs.callPackage ./splitcast-zero/nix/local-probes.nix {};
      zero-capture-proxy = zero.splitcast-zero-obs-proxy;
      zero-capture-lease = zero.splitcast-zero-capture-lease;
      zero-obs-plugin = zero.obs-studio-plugins.splitcast-zero;
      zero-capture-launcher = zero.osu-lazer-capture;
      splitcast-rs-core = splitcast;
      splitcast-web = splitcast;
      splitcast-obs = splitcast.obs;
      splitcast-obs-stock-candidate = pkgs.obs-studio.override {browserSupport = false;};
      splitcast-voicevox = voicevoxPkgs.voicevox-engine;
      splitcast-studio = studio;
    };
    devShells.${system} = {
      default = pkgs.mkShell {
        packages = with pkgs; [cargo rustc rustfmt clippy gcc pkg-config pulseaudio pipewire wireplumber python3 ffmpeg-full openssh coreutils cargo-audit cargo-deny];
      };
      # Disposable Zero hardware probe environment; no host/service activation.
      # Do not opt into the EOL intel-media-sdk package. Check the installed
      # runtime first; VPP is independent of QSV discovery.
      zero-encoding = pkgs.mkShell {
        nativeBuildInputs = with pkgs; [
          cargo rustc rustfmt clippy gcc binutils pkg-config git python3 openssh
          jq util-linux time hyperfine strace tlaplus iproute2 pipewire
        ];
        buildInputs = with pkgs; [libva libdrm libvpl ffmpeg];
        LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (with pkgs; [libva libdrm libvpl]) + ":/run/opengl-driver/lib";
      };
      media-test = pkgs.mkShell {
        inputsFrom = [self.devShells.${system}.default];
        packages = with pkgs; [
          mediamtx splitcast.obs rnnoise-plugin.ladspa xorg-server xauth mesa bubblewrap git
          (python3.withPackages (ps: [ps.websockets]))
        ];
        SPLITCAST_RNNOISE_PLUGIN = "${pkgs.rnnoise-plugin.ladspa}/lib/ladspa/librnnoise_ladspa.so";
        LIBGL_DRIVERS_PATH = "${pkgs.mesa}/lib/dri";
        __EGL_VENDOR_LIBRARY_FILENAMES = "${pkgs.mesa}/share/glvnd/egl_vendor.d/50_mesa.json";
        SPLITCAST_XKB_ROOT = "${pkgs.xkeyboard-config}/share/X11/xkb";
      };
      studio = pkgs.mkShell {
        inputsFrom = [studio];
        packages = with pkgs; [cargo rustc rustfmt clippy gcc pkg-config];
        LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath studio.runtimeLibraries;
      };
      studio-test = pkgs.mkShell {
        inputsFrom = [self.devShells.${system}.studio];
        packages = with pkgs; [cargo rustc gcc python3 xorg-server xdotool mesa fontconfig dejavu_fonts];
        LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath studio.runtimeLibraries;
        SPLITCAST_TEST_MESA_ICD = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json";
        SPLITCAST_TEST_XKB_ROOT = "${pkgs.xkeyboard-config}/share/X11/xkb";
        SPLITCAST_TEST_FONTS = "${pkgs.dejavu_fonts}/share/fonts";
      };
      studio-wayland-test = pkgs.mkShell {
        inputsFrom = [self.devShells.${system}.studio];
        packages = with pkgs; [cargo rustc gcc (python3.withPackages (ps: [ps.pillow])) sway-unwrapped foot grim wtype];
        LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath studio.runtimeLibraries;
        SPLITCAST_TEST_XKB_ROOT = "${pkgs.xkeyboard-config}/share/X11/xkb";
        SPLITCAST_TEST_FONTS = "${pkgs.dejavu_fonts}/share/fonts";
      };
    };
    checks.${system} = {
      zero-devshell-tools = pkgs.runCommand "zero-devshell-tools" {
        inherit (self.devShells.${system}.zero-encoding) nativeBuildInputs buildInputs;
      } ''
        for tool in cargo rustc rustfmt cargo-clippy pkg-config jq taskset time hyperfine strace tlc tlasany ip pw-cli ffmpeg; do
          command -v "$tool"
        done
        rustfmt --version
        cargo clippy --version
        ffmpeg -version
        touch "$out"
      '';
      zero-capture = pkgs.callPackage ./splitcast-zero/nix/checks.nix {
        captureProxy = zero.splitcast-zero-obs-proxy;
        captureLease = zero.splitcast-zero-capture-lease;
        obsPlugin = zero.obs-studio-plugins.splitcast-zero;
        captureLauncher = zero.osu-lazer-capture;
      };
      package = splitcast;
      configs = pkgs.runCommand "splitcast-config-check" {} ''
        ${splitcast}/bin/splitcast selfcheck
        ${splitcast}/bin/splitcast validate --config ${./packages/splitcast-rs/example.toml}
        ${splitcast}/bin/splitcast validate --config ${./packages/splitcast-rs/example-production.toml}
        ${splitcast}/bin/splitcast validate --config ${production}
        touch "$out"
      '';
    };
    overlays.splitcast-zero = import ./splitcast-zero/nix/overlay.nix;
    nixosModules.default = ./nix/modules/nixos.nix;
    homeManagerModules.default = {
      key = "${self.outPath}/nix/modules/home-manager.nix";
      imports = [(import ./nix/modules/home-manager.nix {inherit self;})];
    };
  };
}
