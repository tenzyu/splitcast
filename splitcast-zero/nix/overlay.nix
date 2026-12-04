final: prev:
let
  source = ../scenarios/osu-lazer;
  proxy = final.callPackage ../domains/capture/wayland/proxy.nix {};
  lease = final.callPackage ./capture-lease.nix {};
  plugin = final.callPackage ../adapters/obs/plugin.nix {};
  launcher = final.writeShellScriptBin "osu-lazer-capture" ''
    export PATH="${final.lib.makeBinPath [ final.coreutils final.bash ]}:$PATH"
    export SDL_EGL_LIBRARY="${final.lib.getLib final.libGL}/lib/libEGL.so.1"
    export SDL_VIDEO_DRIVER=wayland
    export OSU_GRAPHICS_RENDERER=gl
    export OSU_GRAPHICS_SURFACE=OpenGL
    export ZC_ALLOW_STOCK_POOL=1
    export ZC_TRACE="''${ZC_TRACE:-0}"
    export ZC_OBS_PROXY="${final.lib.getExe proxy}"
    case "''${1:-}" in
      "") exec ${final.bash}/bin/bash ${source}/launch.sh auto ;;
      --stop) exec ${final.bash}/bin/bash ${source}/launch.sh stop ;;
      --managed) exec ${final.bash}/bin/bash ${source}/launch.sh managed ;;
      --diagnostic) exec ${final.bash}/bin/bash ${source}/launch.sh session ;;
      *) echo "usage: osu-lazer-capture [--stop|--diagnostic|--managed]" >&2; exit 2 ;;
    esac
  '';
  desktop = final.makeDesktopItem {
    name = "osu-lazer-capture";
    desktopName = "osu! lazer (Capture)";
    exec = "osu-lazer-capture";
    icon = "applications-games";
    terminal = false;
    categories = [ "Game" ];
    comment = "Launch osu! with Splitcast Zero capture";
  };
in {
  splitcast-zero-obs-proxy = proxy;
  splitcast-zero-capture-lease = lease;
  obs-studio-plugins = prev.obs-studio-plugins // { splitcast-zero = plugin; };
  osu-lazer-capture = final.symlinkJoin {
    name = "osu-lazer-capture-0.1.4";
    paths = [ launcher desktop ];
    meta.mainProgram = "osu-lazer-capture";
  };
}
