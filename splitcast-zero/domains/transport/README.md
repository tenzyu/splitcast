# Media transport

Owns upstream native ICE nomination, authenticated SSH signaling envelope
exchange and bounded receiver child lifecycle. Depends on flestr-net/core,
not Capture Lease, VAAPI, OBS, game launch or a render node. The actual
encoded-media sender is upstream flestr; this domain does not replace it.

    nix build .#zero-transport-probes
    nix run .#zero-transport-probes -- --nocapture
    nix build .#flestr --out-link result-flestr
    ZC_TEST_RECEIVER="$PWD/result-flestr/bin/flestr-receiver" nix run .#zero-transport-probes -- ice_cli_interop --ignored --nocapture

The final command tests actual upstream CLI signaling and receiver cleanup
on loopback, without a GPU. The integration scenario uses the same implementation.
SSH remains Tailnet-only signaling, with direct ephemeral native ICE media.
No public listener, permanent port opening, relay or static media fallback.
