#!/usr/bin/env python3
"""Check the local dependency direction, upstream pin and retired source paths."""
from pathlib import Path
import tomllib

ROOT = Path(__file__).resolve().parents[1]
LOCAL = {
    "reactive": set(),
    "reactive/ffi": {"reactive"},
    "domains/capture/lease": set(),
    "domains/capture/wayland": set(),
    "domains/evidence": {"reactive"},
    "domains/capture/control": {"reactive", "domains/evidence", "domains/capture/lease"},
    "domains/audio": {"reactive", "domains/evidence", "domains/capture/control"},
    "domains/encoding": {"domains/capture/lease", "reactive"},
    "domains/transport": {"reactive", "domains/evidence"},
    "adapters/flestr": {"domains/capture/lease", "domains/encoding", "reactive", "domains/evidence", "domains/capture/control", "domains/audio", "domains/transport"},
    "adapters/obs/reconcile": {"reactive"},
    "adapters/obs-production": {"reactive", "domains/evidence", "domains/transport"},
    "scenarios/native-ice": {"domains/capture/lease", "domains/transport", "adapters/flestr", "reactive", "domains/evidence", "domains/capture/control", "domains/audio", "adapters/obs-production"},
}
EXTERNAL = {
    "reactive": set(),
    "reactive/ffi": set(),
    "domains/capture/lease": set(),
    "domains/capture/wayland": {"wl-proxy", "libc", "cc"},
    "domains/evidence": {"anyhow", "getrandom", "serde_json"},
    "domains/capture/control": {"anyhow"},
    "domains/audio": {"anyhow", "libc", "serde_json"},
    "domains/encoding": set(),
    "domains/transport": {"anyhow", "hex", "base64", "getrandom", "serde_json", "flestr-core", "flestr-net"},
    "adapters/flestr": {"anyhow", "flestr", "flestr-core", "flestr-media", "flestr-platform", "serde_json", "sha2"},
    "adapters/obs/reconcile": set(),
    "adapters/obs-production": {"anyhow"},
    "scenarios/native-ice": {"anyhow", "flestr", "libc", "serde_json"},
}
pins = set()
for owner, allowed in LOCAL.items():
    manifest = ROOT / owner / "Cargo.toml"
    data = tomllib.loads(manifest.read_text())
    scopes = [data, *data.get("target", {}).values()]
    local, external = set(), set()
    for scope in scopes:
        for section in ("dependencies", "build-dependencies", "dev-dependencies"):
            for name, dependency in scope.get(section, {}).items():
                spec = dependency if isinstance(dependency, dict) else {}
                if "path" in spec:
                    path = (manifest.parent / spec["path"]).resolve()
                    assert (path / "Cargo.toml").is_file(), f"missing {path}"
                    local.add(str(path.relative_to(ROOT)))
                else:
                    external.add(spec.get("package", name))
                if name.startswith("flestr") and "git" in spec:
                    pins.add((spec["git"], spec.get("rev")))
    assert local == allowed, f"{owner}: local edges {local} != {allowed}"
    assert external == EXTERNAL[owner], f"{owner}: external edges {external} != {EXTERNAL[owner]}"
    print(f"{owner}: dependencies OK")
assert len(pins) == 1 and next(iter(pins))[1], f"flestr pin drift: {pins}"
assert not (ROOT / "domains/capture/obs-native").exists(), "retired mixed source tree"
assert not (ROOT / "domains/encoding/flestr-adapter").exists(), "retired mixed source tree"
assert not (ROOT / "domains/capture/legacy").exists(), "historical experiments in runtime tree"

# The C protocol is canonical. Cross-owner consumers include/link only it.
protocol = ROOT / "domains/capture/lease/lease_protocol.c"
assert protocol.is_file()
for owner in ("domains/capture", "domains/encoding", "domains/transport"):
    for path in (ROOT / owner).rglob("*"):
        if not path.is_file() or path.suffix not in (".rs", ".c", ".h", ".toml", ".nix") or "target" in path.parts:
            continue
        content = path.read_text()
        assert "adapters/obs" not in content and "obs-native/" not in content, f"OBS dependency in {path}"
for name in ("build.sh", "plugin.nix", "tests/run.sh"):
    content = (ROOT / "adapters/obs" / name).read_text()
    assert "lease_broker.c" not in content and "domains/encoding" not in content and "domains/transport" not in content, name
assert "domains/encoding" not in (ROOT / "domains/transport/Cargo.toml").read_text()
assert not (ROOT / "scenarios/native-ice/src/session/resources").exists(), "scenario owns domain resource implementations"
print(f"Boundary contract PASS; upstream pin {next(iter(pins))[1]}")

for path in (
    ROOT / "nix/overlay.nix",
    ROOT / "nix/capture-lease.nix",
    ROOT / "domains/capture/wayland/proxy.nix",
    ROOT / "adapters/obs/plugin.nix",
):
    assert "research/" not in path.read_text(), f"research dependency in {path}"
