# Isolated producer build, never installed system-wide. Caller must choose the
# exact nixpkgs revision that supplied the game's currently loaded Mesa.
{ pkgs }:
assert builtins.elem pkgs.mesa.version [ "26.1.8" "26.3.1" ];
pkgs.mesa.overrideAttrs (old: {
  postPatch = (old.postPatch or "") + ''
    substituteInPlace src/egl/drivers/dri2/egl_dri2.h \
      --replace-fail 'color_buffers[4], *back, *current;' 'color_buffers[6], *back, *current;'
    substituteInPlace src/egl/drivers/dri2/platform_wayland.c \
      --replace-fail '      /* If we don'"'"'t have a buffer, then block on the server to release one for' \
      '      if (getenv("ZC_MESA_POOL_TRACE")) _eglLog(_EGL_WARNING, "ZC_MESA_POOL_EXHAUSTED");
      /* If we don'"'"'t have a buffer, then block on the server to release one for'
  '';
  postInstall = (old.postInstall or "") + ''
    mkdir -p "$out/share"
    printf '%s\n' 'baseline=4 reserve=2' > "$out/share/zc-mesa-reserve"
  '';
})
