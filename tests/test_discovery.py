from __future__ import annotations

from typing import Any, ClassVar

import pytest
from zeroconf import ServiceInfo

from trussium_mcp_sandbox import discovery


class _FakeZeroconf:
    instances: ClassVar[list[_FakeZeroconf]] = []

    def __init__(self, **_kwargs: Any) -> None:
        self.registered: list[ServiceInfo] = []
        self.unregistered: list[ServiceInfo] = []
        self.closed = False
        self.instances.append(self)

    def register_service(self, service: ServiceInfo) -> None:
        self.registered.append(service)

    def unregister_service(self, service: ServiceInfo) -> None:
        self.unregistered.append(service)

    def close(self) -> None:
        self.closed = True


def test_advertisement_is_opt_in_and_never_contains_secrets(monkeypatch: Any) -> None:
    monkeypatch.setenv("SANDBOX_DISCOVERY_ENABLED", "true")
    monkeypatch.setenv("SANDBOX_NODE_ID", "studio-mac")
    monkeypatch.setenv("SANDBOX_DISCOVERY_INTERFACE", "192.168.1.42")
    monkeypatch.setenv("MCP_SANDBOX_TOKEN", "secret-token")
    monkeypatch.setenv("SANDBOX_FLEET_APPROVAL_SECRET", "approval-secret")
    monkeypatch.setenv("WORKSPACE_ROOT", "/private/workspace")
    monkeypatch.delenv("SANDBOX_TLS_CERTFILE", raising=False)
    monkeypatch.delenv("SANDBOX_TLS_KEYFILE", raising=False)
    _FakeZeroconf.instances.clear()
    monkeypatch.setattr(discovery, "Zeroconf", _FakeZeroconf)

    advertiser = discovery.configured_advertiser(port=8080, capabilities=["browser", "files"])
    assert advertiser is not None
    advertiser.start()

    service = _FakeZeroconf.instances[-1].registered[0]
    props: dict[str, str] = {}
    for key, value in service.properties.items():
        assert isinstance(key, bytes)
        assert isinstance(value, bytes)
        props[key.decode()] = value.decode()
    assert service.type == discovery.SERVICE_TYPE
    assert service.port == 8080
    assert service.server is not None
    assert service.server.endswith(".local.")
    assert service.addresses == [b"\xc0\xa8\x01\x2a"]
    assert props == {
        "version": "1",
        "node_id": "studio-mac",
        "capabilities": "browser,files",
        "scheme": "http",
    }
    assert "secret-token" not in str(props)
    assert "approval-secret" not in str(props)
    assert "/private/workspace" not in str(props)

    advertiser.close()
    zc = _FakeZeroconf.instances[-1]
    assert zc.unregistered == [service]
    assert zc.closed


def test_discovery_is_disabled_by_default(monkeypatch: Any) -> None:
    monkeypatch.delenv("SANDBOX_DISCOVERY_ENABLED", raising=False)
    assert discovery.configured_advertiser(port=8080, capabilities=["files"]) is None


@pytest.mark.parametrize("missing", ["node_id", "token"])
def test_advertisement_requires_stable_authenticated_node(monkeypatch: Any, missing: str) -> None:
    monkeypatch.setenv("SANDBOX_DISCOVERY_ENABLED", "true")
    monkeypatch.setenv("SANDBOX_NODE_ID", "node-a")
    monkeypatch.setenv("MCP_SANDBOX_TOKEN", "node-token")
    monkeypatch.setenv("SANDBOX_DISCOVERY_INTERFACE", "192.168.1.42")
    monkeypatch.setenv("SANDBOX_NODE_TOKEN", "node-token")
    monkeypatch.delenv("SANDBOX_TLS_CERTFILE", raising=False)
    monkeypatch.delenv("SANDBOX_TLS_KEYFILE", raising=False)
    if missing == "node_id":
        monkeypatch.delenv("SANDBOX_NODE_ID")
    else:
        monkeypatch.delenv("MCP_SANDBOX_TOKEN")
        monkeypatch.delenv("SANDBOX_NODE_TOKEN")

    monkeypatch.setattr(discovery, "Zeroconf", _FakeZeroconf)
    advertiser = discovery.configured_advertiser(port=8080, capabilities=["files"])
    assert advertiser is not None
    with pytest.raises(ValueError):
        advertiser.start()


def test_tls_configuration_is_advertised_and_requires_both_paths(monkeypatch: Any) -> None:
    monkeypatch.setenv("SANDBOX_DISCOVERY_ENABLED", "true")
    monkeypatch.setenv("SANDBOX_NODE_ID", "node-a")
    monkeypatch.setenv("MCP_SANDBOX_TOKEN", "node-token")
    monkeypatch.setenv("SANDBOX_DISCOVERY_INTERFACE", "192.168.1.42")
    monkeypatch.setenv("SANDBOX_TLS_CERTFILE", "/etc/trussium/tls.crt")
    monkeypatch.setenv("SANDBOX_TLS_KEYFILE", "/etc/trussium/tls.key")
    _FakeZeroconf.instances.clear()
    monkeypatch.setattr(discovery, "Zeroconf", _FakeZeroconf)
    advertiser = discovery.configured_advertiser(port=8443, capabilities=["files"])
    assert advertiser is not None
    advertiser.start()
    service = _FakeZeroconf.instances[-1].registered[0]
    assert service.port == 8443
    assert service.properties[b"scheme"] == b"https"

    advertiser.close()
    monkeypatch.delenv("SANDBOX_TLS_KEYFILE")
    advertiser = discovery.configured_advertiser(port=8443, capabilities=["files"])
    assert advertiser is not None
    with pytest.raises(ValueError, match="both SANDBOX_TLS_CERTFILE"):
        advertiser.start()


def test_node_id_must_fit_a_dns_instance_label(monkeypatch: Any) -> None:
    monkeypatch.setenv("SANDBOX_DISCOVERY_ENABLED", "true")
    monkeypatch.setenv("SANDBOX_NODE_ID", f"{'a' * 62}.x")
    monkeypatch.setenv("MCP_SANDBOX_TOKEN", "node-token")
    monkeypatch.setattr(discovery, "Zeroconf", _FakeZeroconf)
    advertiser = discovery.configured_advertiser(port=8080, capabilities=["files"])
    assert advertiser is not None
    with pytest.raises(ValueError, match="single DNS label"):
        advertiser.start()


def test_discovery_hostname_must_be_a_valid_local_dns_name(monkeypatch: Any) -> None:
    monkeypatch.setenv("SANDBOX_DISCOVERY_ENABLED", "true")
    monkeypatch.setenv("SANDBOX_NODE_ID", "node-a")
    monkeypatch.setenv("MCP_SANDBOX_TOKEN", "node-token")
    monkeypatch.setenv("SANDBOX_DISCOVERY_HOSTNAME", "bad hostname")
    monkeypatch.setenv("SANDBOX_DISCOVERY_INTERFACE", "192.168.1.42")
    monkeypatch.setattr(discovery, "Zeroconf", _FakeZeroconf)
    advertiser = discovery.configured_advertiser(port=8080, capabilities=["files"])
    assert advertiser is not None
    with pytest.raises(ValueError, match="valid DNS labels"):
        advertiser.start()
