from __future__ import annotations

import asyncio
import socket
import threading
from types import SimpleNamespace
from typing import Any, ClassVar

import ifaddr
import pytest
from fastapi.testclient import TestClient
from zeroconf import ServiceInfo

import trussium_mcp_sandbox.app as app_module
from trussium_mcp_sandbox import discovery


class _FakeZeroconf:
    instances: ClassVar[list[_FakeZeroconf]] = []

    def __init__(self, **kwargs: Any) -> None:
        self.kwargs = kwargs
        self.registered: list[ServiceInfo] = []
        self.unregistered: list[ServiceInfo] = []
        self.updated: list[ServiceInfo] = []
        self.closed = False
        self.instances.append(self)

    def register_service(self, service: ServiceInfo) -> None:
        self.registered.append(service)

    def unregister_service(self, service: ServiceInfo) -> None:
        self.unregistered.append(service)

    def update_service(self, service: ServiceInfo) -> None:
        self.updated.append(service)

    def close(self) -> None:
        self.closed = True


def _configure_node(monkeypatch: Any, node_id: str = "studio-mac") -> None:
    monkeypatch.setenv("SANDBOX_MDNS_ENABLED", "true")
    monkeypatch.setenv("SANDBOX_NODE_ID", node_id)
    monkeypatch.setenv("SANDBOX_NODE_TOKEN", "secret-token")
    monkeypatch.setenv("SANDBOX_MDNS_HOSTNAME", "sandbox-host")
    monkeypatch.setenv("SANDBOX_DISCOVERY_INTERFACE", "192.168.1.42")
    monkeypatch.delenv("SANDBOX_TLS_CERTFILE", raising=False)
    monkeypatch.delenv("SANDBOX_TLS_KEYFILE", raising=False)
    _FakeZeroconf.instances.clear()
    monkeypatch.setattr(discovery, "Zeroconf", _FakeZeroconf)
    monkeypatch.setattr(ifaddr, "get_adapters", lambda: [_adapter("192.168.1.42")])


def _adapter(*addresses: str) -> Any:
    return SimpleNamespace(ips=[SimpleNamespace(is_IPv4=True, ip=address) for address in addresses])


def test_advertisement_is_opt_in_and_never_contains_secrets(monkeypatch: Any) -> None:
    monkeypatch.delenv("SANDBOX_MDNS_ENABLED", raising=False)
    monkeypatch.delenv("SANDBOX_DISCOVERY_ENABLED", raising=False)
    assert discovery.configured_advertiser() is None

    _configure_node(monkeypatch)
    monkeypatch.setenv("SANDBOX_FLEET_APPROVAL_SECRET", "approval-secret")
    monkeypatch.setenv("WORKSPACE_ROOT", "/private/workspace")
    advertiser = discovery.configured_advertiser(port=8080, capabilities=["browser", "files"])
    assert advertiser is not None
    advertiser.start()

    zc = _FakeZeroconf.instances[-1]
    service = zc.registered[0]
    props = {
        key.decode(): value.decode()
        for key, value in service.properties.items()
        if value is not None
    }
    assert service.type == discovery.SERVICE_TYPE
    assert service.port == 8080
    assert service.server is not None
    assert service.server.endswith(".local.")
    assert service.addresses == [b"\xc0\xa8\x01\x2a"]
    assert props == {
        "version": "1",
        "node_id": "studio-mac",
        "hostname": "sandbox-host.local",
        "capabilities": "browser,files",
        "scheme": "http",
    }
    assert service.name.startswith("Trussium-")
    assert "secret-token" not in str(props)
    assert "approval-secret" not in str(props)
    assert "/private/workspace" not in str(props)

    advertiser.close()
    assert zc.unregistered == [service]
    assert zc.closed


def test_legacy_discovery_setting_remains_supported(monkeypatch: Any) -> None:
    monkeypatch.delenv("SANDBOX_MDNS_ENABLED", raising=False)
    monkeypatch.setenv("SANDBOX_DISCOVERY_ENABLED", "true")
    monkeypatch.setenv("SANDBOX_NODE_ID", "node-a")
    monkeypatch.setenv("MCP_SANDBOX_TOKEN", "token")
    advertiser = discovery.configured_advertiser()
    assert advertiser is not None


@pytest.mark.parametrize("missing", ["node_id", "token"])
def test_advertisement_requires_stable_authenticated_node(monkeypatch: Any, missing: str) -> None:
    _configure_node(monkeypatch)
    if missing == "node_id":
        monkeypatch.delenv("SANDBOX_NODE_ID")
    else:
        monkeypatch.delenv("SANDBOX_NODE_TOKEN")
    advertiser = discovery.configured_advertiser()
    assert advertiser is not None
    with pytest.raises(ValueError):
        advertiser.start()


def test_hostname_must_be_a_valid_local_dns_name(monkeypatch: Any) -> None:
    _configure_node(monkeypatch)
    monkeypatch.setenv("SANDBOX_MDNS_HOSTNAME", "bad hostname")
    with pytest.raises(ValueError, match="valid DNS labels"):
        discovery.configured_advertiser()


def test_duplicate_friendly_hostnames_keep_unique_service_identity(monkeypatch: Any) -> None:
    _configure_node(monkeypatch, "node-a")
    first = discovery.configured_advertiser()
    assert first is not None
    first.start()
    first_record = _FakeZeroconf.instances[-1].registered[0]

    _configure_node(monkeypatch, "node-b")
    second = discovery.configured_advertiser()
    assert second is not None
    second.start()
    second_record = _FakeZeroconf.instances[-1].registered[0]

    assert first_record.properties[b"hostname"] == second_record.properties[b"hostname"]
    assert first_record.name != second_record.name
    assert first_record.server != second_record.server


def test_address_changes_refresh_same_node_record(monkeypatch: Any) -> None:
    _configure_node(monkeypatch)
    monkeypatch.delenv("SANDBOX_DISCOVERY_INTERFACE")
    addresses = ["192.168.1.42"]

    monkeypatch.setattr(
        ifaddr,
        "get_adapters",
        lambda: [_adapter(addresses[0])],
    )

    advertiser = discovery.configured_advertiser()
    assert advertiser is not None
    advertiser.start()
    zc = _FakeZeroconf.instances[-1]
    record = zc.registered[0]
    original_name = record.name
    addresses[0] = "192.168.1.43"
    assert advertiser.refresh() is True
    assert zc.updated == [record]
    assert record.name == original_name
    assert record.addresses == [b"\xc0\xa8\x01\x2b"]
    assert advertiser.refresh() is False
    advertiser.close()


def test_address_loss_withdraws_and_recovery_reregisters_stable_service(monkeypatch: Any) -> None:
    _configure_node(monkeypatch)
    monkeypatch.delenv("SANDBOX_DISCOVERY_INTERFACE")
    addresses = ["192.168.1.42"]

    monkeypatch.setattr(
        ifaddr,
        "get_adapters",
        lambda: [_adapter(addresses[0])] if addresses[0] else [],
    )

    advertiser = discovery.configured_advertiser()
    assert advertiser is not None
    advertiser.start()
    original = _FakeZeroconf.instances[-1].registered[0]
    first_zeroconf = _FakeZeroconf.instances[-1]

    addresses[0] = ""
    assert advertiser.refresh() is True
    assert first_zeroconf.unregistered == [original]
    assert first_zeroconf.closed
    assert advertiser.refresh() is False

    addresses[0] = "192.168.1.43"
    assert advertiser.refresh() is True
    recovered = _FakeZeroconf.instances[-1].registered[0]
    assert recovered.name == original.name
    assert recovered.server == original.server
    assert recovered.addresses == [b"\xc0\xa8\x01\x2b"]
    advertiser.close()


def test_advertisement_uses_enumerated_interfaces_without_dns(monkeypatch: Any) -> None:
    _configure_node(monkeypatch)
    monkeypatch.delenv("SANDBOX_DISCOVERY_INTERFACE")
    monkeypatch.setattr(
        ifaddr,
        "get_adapters",
        lambda: [
            _adapter("127.0.0.1", "169.254.4.2", "192.168.1.42", "8.8.8.8"),
            _adapter("192.168.1.42"),
        ],
    )

    def fail_dns(*_args: Any, **_kwargs: Any) -> None:
        raise OSError("DNS unavailable")

    monkeypatch.setattr(socket, "getaddrinfo", fail_dns)

    addresses = discovery._lan_addresses()
    assert addresses == [b"\xc0\xa8\x01\x2a"]

    advertiser = discovery.configured_advertiser()
    assert advertiser is not None
    advertiser.start()
    zc = _FakeZeroconf.instances[-1]
    assert "interfaces" not in zc.kwargs
    assert zc.kwargs["ip_version"].name == "V4Only"
    assert zc.registered[0].addresses == [b"\xc0\xa8\x01\x2a"]
    advertiser.close()


def test_configured_interface_selects_only_that_enumerated_address(monkeypatch: Any) -> None:
    _configure_node(monkeypatch)
    monkeypatch.setattr(
        ifaddr,
        "get_adapters",
        lambda: [_adapter("192.168.1.42", "10.0.0.9")],
    )
    assert discovery._lan_addresses("10.0.0.9") == [b"\x0a\x00\x00\x09"]
    assert discovery._lan_addresses("192.168.1.99") == []


def test_advertisement_uses_zeroconf_default_interfaces_when_unconfigured(
    monkeypatch: Any,
) -> None:
    _configure_node(monkeypatch)
    monkeypatch.delenv("SANDBOX_DISCOVERY_INTERFACE")
    monkeypatch.setattr(
        ifaddr,
        "get_adapters",
        lambda: [_adapter("192.168.1.42")],
    )

    advertiser = discovery.configured_advertiser()
    assert advertiser is not None
    advertiser.start()

    zc = _FakeZeroconf.instances[-1]
    assert "interfaces" not in zc.kwargs
    assert zc.kwargs["ip_version"].name == "V4Only"
    advertiser.close()


def test_selected_advertised_address_does_not_bind_multicast_listener(
    monkeypatch: Any,
) -> None:
    _configure_node(monkeypatch)
    advertiser = discovery.configured_advertiser()
    assert advertiser is not None
    advertiser.start()

    zc = _FakeZeroconf.instances[-1]
    assert "interfaces" not in zc.kwargs
    assert zc.kwargs["ip_version"].name == "V4Only"
    assert zc.registered[0].addresses == [b"\xc0\xa8\x01\x2a"]
    advertiser.close()


def test_no_private_lan_address_fails_advertisement_safely(monkeypatch: Any) -> None:
    _configure_node(monkeypatch)
    monkeypatch.delenv("SANDBOX_DISCOVERY_INTERFACE")
    monkeypatch.setattr(ifaddr, "get_adapters", lambda: [_adapter("127.0.0.1")])
    advertiser = discovery.configured_advertiser()
    assert advertiser is not None
    with pytest.raises(OSError, match="No private LAN IPv4"):
        advertiser.start()


def test_tls_scheme_follows_listener_configuration(monkeypatch: Any) -> None:
    _configure_node(monkeypatch)
    monkeypatch.setenv("SANDBOX_TLS_CERTFILE", "/etc/trussium/tls.crt")
    monkeypatch.setenv("SANDBOX_TLS_KEYFILE", "/etc/trussium/tls.key")
    advertiser = discovery.configured_advertiser(port=8443)
    assert advertiser is not None
    advertiser.start()
    service = _FakeZeroconf.instances[-1].registered[0]
    assert service.port == 8443
    assert service.properties[b"scheme"] == b"https"
    advertiser.close()

    monkeypatch.delenv("SANDBOX_TLS_KEYFILE")
    advertiser = discovery.configured_advertiser(port=8443)
    assert advertiser is not None
    with pytest.raises(ValueError, match="both SANDBOX_TLS_CERTFILE"):
        advertiser.start()


def test_discovery_interface_requires_private_ipv4(monkeypatch: Any) -> None:
    _configure_node(monkeypatch)
    monkeypatch.setenv("SANDBOX_DISCOVERY_INTERFACE", "en0")
    advertiser = discovery.configured_advertiser()
    assert advertiser is not None
    with pytest.raises(ValueError, match="private IPv4 address"):
        advertiser.start()


def test_multicast_start_failure_does_not_take_down_sandbox(
    monkeypatch: Any, tmp_path: Any
) -> None:
    class BrokenAdvertiser:
        def start(self) -> None:
            raise OSError("multicast blocked")

        def close(self) -> None:
            pass

    monkeypatch.setattr(app_module, "configured_advertiser", lambda **_kwargs: BrokenAdvertiser())
    with TestClient(app_module.create_app(workspace_root=tmp_path)) as client:
        assert client.get("/health/live").json() == {"status": "ok"}


def test_advertiser_lifecycle_runs_outside_asyncio_event_loop(
    monkeypatch: Any, tmp_path: Any
) -> None:
    """Synchronous Zeroconf operations must not block FastAPI's lifespan loop."""

    class ThreadCheckingAdvertiser:
        def __init__(self) -> None:
            self.calls: list[str] = []
            self.refreshed = threading.Event()

        def _record(self, operation: str) -> None:
            try:
                asyncio.get_running_loop()
            except RuntimeError:
                self.calls.append(operation)
            else:
                raise AssertionError(f"{operation} ran on the asyncio event loop")

        def start(self) -> None:
            self._record("start")

        def refresh(self) -> bool:
            self._record("refresh")
            self.refreshed.set()
            return True

        def close(self) -> None:
            self._record("close")

    advertiser = ThreadCheckingAdvertiser()
    monkeypatch.setenv("SANDBOX_MDNS_ENABLED", "true")
    monkeypatch.setenv("PORT", "18080")
    monkeypatch.setattr(app_module, "_DISCOVERY_REFRESH_INTERVAL_SECONDS", 0.01)
    monkeypatch.setattr(app_module, "configured_advertiser", lambda **_kwargs: advertiser)

    with TestClient(app_module.create_app(workspace_root=tmp_path)) as client:
        assert client.get("/health/live").json() == {"status": "ok"}
        assert advertiser.refreshed.wait(timeout=1)

    assert advertiser.calls == ["start", "refresh", "close"]
