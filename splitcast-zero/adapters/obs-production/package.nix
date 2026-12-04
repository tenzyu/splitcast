{ lib, writeShellApplication, python3, obs, xorg-server, xkeyboard-config, ffmpeg }:
let
  python = python3.withPackages (ps: [ps.websockets]);
in writeShellApplication {
  name = "splitcast-zero-production";
  runtimeInputs = [python obs xorg-server ffmpeg];
  text = ''
    export ZC_XKB_ROOT=${xkeyboard-config}/share/X11/xkb
    exec ${python}/bin/python3 ${./production.py} "$@"
  '';
  meta.description = "Isolated Splitcast Zero OBS recording/composition consumer";
}
