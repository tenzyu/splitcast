# OBS adapter

The OBS plugin is an optional Capture Lease consumer. It owns DMA-BUF texture
import/cache, displayed generation and real final read fence F. It neither
launches the producer nor builds the broker, VAAPI or WAN stack.

    bash splitcast-zero/adapters/obs/tests/run.sh
    nix build .#zero-obs-plugin

The existing OBS source ID and wire-v3 flag-zero mode are preserved. The
historical manual install scripts remain in this directory for an explicitly
authorized disposable test. They no longer build the capture proxy.
