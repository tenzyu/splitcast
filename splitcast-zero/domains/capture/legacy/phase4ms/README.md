# OBS OpenGL capture pacing experiment

Use the already-installed OBS obs-vkcapture 1.5.5 receiver. Build only a separate sender/launcher, not the NixOS system. The control protocol is unchanged.

```sh
nix build --impure --file experiments/obs-vkcapture/package.nix --out-link result-obs-vkcapture
env INTEL_DEBUG=noccs SDL_VIDEO_DRIVER=wayland OSU_GRAPHICS_RENDERER=gl OSU_GRAPHICS_SURFACE=OpenGL \
  ./result-obs-vkcapture/bin/obs-gamecapture-paced 'osu!'
```

Set OBS_VKCAPTURE_GL_FPS=0 to compare uncapped capture, or 60 (default), 90, 120. The hook admits at most one blit per monotonic-clock slot, with no sleep or catch-up. It may admit two nearby blits across a slot boundary; this is not a strict minimum inter-blit interval or a guarantee of unique 60fps. Resize checks are deferred until an admitted slot. The sender logs the admitted blit rate approximately every five seconds; this is submission rate, not decoded output cadence. Use the existing capture source and disable PipeWire capture during the test. Preserve the EGL override, Direct Scanout and the game's uncapped rendering. No activation or merge is needed. Actual build and physical acceptance remain open.
