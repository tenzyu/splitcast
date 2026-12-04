#!/usr/bin/env python3
"""Verify that the stable capture build has no integration dependencies."""
from pathlib import Path
import tomllib
ROOT = Path(__file__).resolve().parents[1]
owners = {"domains/capture/wayland": {"wl-proxy", "libc", "cc"}}
if (ROOT / "domains/capture/lease/Cargo.toml").is_file():
    owners["domains/capture/lease"] = set()
for owner, expected in owners.items():
    manifest = ROOT / owner / "Cargo.toml"
    data = tomllib.loads(manifest.read_text())
    external = set()
    for scope in (data, *data.get("target", {}).values()):
        for section in ("dependencies", "build-dependencies", "dev-dependencies"):
            for name, dependency in scope.get(section, {}).items():
                spec = dependency if isinstance(dependency, dict) else {}
                assert "path" not in spec, f"unexpected local dependency: {owner}/{name}"
                external.add(spec.get("package", name))
    assert external == expected, f"{owner}: {external} != {expected}"
    print(f"{owner}: dependencies OK")
for retired in ("domains/capture/obs-native", "domains/capture/legacy"):
    assert not (ROOT / retired).exists(), f"retired source owner: {retired}"
for experimental in ("domains/encoding", "domains/transport", "adapters/flestr", "adapters/obs-production", "scenarios/native-ice"):
    assert not (ROOT / experimental).exists(), f"integration included in stable capture: {experimental}"
assert (ROOT / "domains/capture/lease/lease_protocol.c").is_file()
for path in (ROOT / "domains/capture").rglob("*"):
    if path.is_file() and path.suffix in (".rs", ".c", ".h", ".toml", ".nix") and "target" not in path.parts:
        content = path.read_text()
        assert "adapters/obs" not in content and "obs-native/" not in content, f"adapter dependency in {path}"
for name in ("build.sh", "plugin.nix", "tests/run.sh"):
    content = (ROOT / "adapters/obs" / name).read_text()
    assert "lease_broker.c" not in content and "domains/encoding" not in content, name
for path in [ROOT / "nix/overlay.nix", ROOT / "nix/capture-lease.nix", ROOT / "domains/capture/wayland/proxy.nix", ROOT / "adapters/obs/plugin.nix"]:
    assert "research/" not in path.read_text(), f"research dependency in {path}"
print("Stable capture boundary contract PASS")
