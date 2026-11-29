(import ./package.nix).overrideAttrs (old: {
  postPatch = (old.postPatch or "") + ''
    cp ${./acquisition-start-to-start.rs} src/acquisition.rs
  '';
})
