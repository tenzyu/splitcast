{ acquisitionSource }:
let
  pkgs = (builtins.getFlake "github:NixOS/nixpkgs/e21fec321d73511849707a7585e4ea155ee4bf40")
    .legacyPackages.${builtins.currentSystem};
in
pkgs.wl-screenrec.overrideAttrs (old: {
  patches = (old.patches or []) ++ [ ./acquisition.patch ];
  postPatch = (old.postPatch or "") + ''
    cp ${acquisitionSource} src/acquisition.rs
  '';
})
