# osu-lazer scenario

Owns explicit app ID, producer command, game-only environment, process-scoped
authorization, launcher and diagnostic menu/replay workflow. Capture proxy
takes app ID and producer argv; it has no hard-coded game executable.

    nix build .#zero-capture-launcher --out-link result-capture
    ./result-capture/bin/osu-lazer-capture
    ./result-capture/bin/osu-lazer-capture --stop

Matching proxy and launcher must come from one revision. The existing desktop
entry, runtime directory and packaged binary names remain compatible. Never
use ordinary gameplay for hardware fault injection. No automatic fallback,
driver change or nixfiles activation.
