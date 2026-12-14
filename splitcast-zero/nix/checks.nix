{ lib, runCommand, gcc, cargo, rustc, python3, ffmpeg, bash, coreutils
, captureProxy, captureLease, obsPlugin, captureLauncher }:
assert captureProxy.version == obsPlugin.version;
assert captureProxy.version == captureLease.version;
assert lib.getVersion captureLauncher == captureProxy.version;
runCommand "splitcast-zero-capture-check-${captureProxy.version}" {
  nativeBuildInputs = [ gcc cargo rustc python3 ffmpeg bash coreutils ];
  src = lib.cleanSource ../.;
} ''
  cp -R "$src" source
  chmod -R u+w source
  cd source
  python3 verification/check-boundaries.py
  bash domains/capture/lease/tests/run.sh
  bash adapters/obs/tests/run.sh
  for script in scenarios/osu-lazer/*.sh release/promote.sh; do
    bash -n "$script"
  done
  python3 -m unittest discover -s scenarios/osu-lazer/tests -p 'test_*.py'
  python3 -m unittest discover -s verification/tests -p 'test_*.py'
  test -x ${captureLease}/bin/probe
  test -x ${captureProxy}/bin/zc-obs-proxy
  test -f ${obsPlugin}/lib/obs-plugins/splitcast-zero-obs.so
  test -x ${captureLauncher}/bin/osu-lazer-capture
  grep -Fx 'Exec=osu-lazer-capture' ${captureLauncher}/share/applications/osu-lazer-capture.desktop
  grep -Fx 'Terminal=false' ${captureLauncher}/share/applications/osu-lazer-capture.desktop
  touch "$out"
''
