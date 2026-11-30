let
  flake = builtins.getFlake (toString ../..);
  pkgs = flake.inputs.nixpkgs.legacyPackages.x86_64-linux;
  hook = pkgs.obs-studio-plugins.obs-vkcapture.overrideAttrs (old: {
    patches = (old.patches or []) ++ [ ./acquisition-pacing.patch ];
    cmakeFlags = (old.cmakeFlags or []) ++ [ "-DBUILD_PLUGIN=OFF" ];
    postInstall = "";
  });
in
pkgs.writeShellScriptBin "obs-gamecapture-paced" ''
  export SDL_EGL_LIBRARY="${pkgs.lib.getLib pkgs.libGL}/lib/libEGL.so.1"
  export OBS_VKCAPTURE_GL_FPS="''${OBS_VKCAPTURE_GL_FPS:-60}"
  exec ${hook}/bin/obs-gamecapture "$@"
''
