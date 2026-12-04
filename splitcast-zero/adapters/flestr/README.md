# Flestr encoder adapter

Owns the upstream native VAAPI/QSV provider, same-display surfaces, two NV12
slots, completion accounting and admission feedback. Depends on Capture Lease,
Encoding and the pinned upstream APIs. No SSH, ICE or game launch.

    nix build .#zero-encoder-probes
    nix run .#zero-encoder-probes -- isolated_vaapi_rate_probe --ignored --nocapture

Hardware tests require the matching authorized isolated capture launcher.
Use the existing environment variables in the [integration procedure](../../scenarios/native-ice/README.md).
Managed loopback and Native ICE live in scenarios/native-ice; transport-only
tests live in domains/transport. No private keys, raw media or fallback.
[Previous adapter evidence](../../research/flestr-baseline.md).
