{ config, lib, pkgs, ... }:
let
  cfg = config.programs.splitcast-zero;
  source = ../domains/capture/obs-native;
  proxy = pkgs.callPackage (source + "/proxy.nix") {};
  plugin = pkgs.callPackage (source + "/plugin.nix") {
    obs-studio = config.programs.obs-studio.package;
  };
  launcher = pkgs.writeShellScriptBin "osu-lazer-zero" ''
    export PATH="${lib.makeBinPath [ pkgs.coreutils pkgs.bash ]}:$PATH"
    export SDL_EGL_LIBRARY="${lib.getLib pkgs.libGL}/lib/libEGL.so.1"
    export SDL_VIDEO_DRIVER=wayland
    export OSU_GRAPHICS_RENDERER=gl
    export OSU_GRAPHICS_SURFACE=OpenGL
    export ZC_ALLOW_STOCK_POOL=1
    export ZC_TRACE=0
    export ZC_OBS_PROXY="${lib.getExe proxy}"
    exec ${pkgs.bash}/bin/bash ${source}/launch.sh session
  '';
in {
  options.programs.splitcast-zero.enable = lib.mkEnableOption "Splitcast Zero retained DMA-BUF OBS capture";
  config = lib.mkIf cfg.enable {
    assertions = [{
      assertion = config.programs.obs-studio.enable;
      message = "Splitcast Zero requires OBS Studio.";
    }];
    programs.obs-studio.plugins = [ plugin ];
    home.packages = [ launcher ];
  };
}
