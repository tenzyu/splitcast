let
  pkgs = (builtins.getFlake "github:NixOS/nixpkgs/e21fec321d73511849707a7585e4ea155ee4bf40")
    .legacyPackages.${builtins.currentSystem};
in
pkgs.jay.overrideAttrs (old: {
  patches = (old.patches or []) ++ [ ./jay-capture-timestamp-estimate.patch ];
})
