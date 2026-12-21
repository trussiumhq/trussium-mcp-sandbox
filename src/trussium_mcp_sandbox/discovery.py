"""Opt-in mDNS/DNS-SD advertising for authenticated Sandbox fleet nodes."""

from __future__ import annotations

import hashlib
import ipaddress
import os
import re
import socket
from typing import Any

import ifaddr
from zeroconf import Error as ZeroconfError
from zeroconf import IPVersion, ServiceInfo, Zeroconf

SERVICE_TYPE = "_trussium-mcp._tcp.local."
_DNS_LABEL = re.compile(r"^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$", re.IGNORECASE)
_ALLOWED_CAPABILITIES = frozenset({"mcp", "files", "browser", "desktop"})


def _lan_addresses(interface: str = "") -> list[bytes]:
    """Return private IPv4 addresses from local interfaces without DNS lookup."""
    selected_interface = ipaddress.IPv4Address(interface) if interface else None
    result: list[bytes] = []
    try:
        adapters = ifaddr.get_adapters()
    except OSError:
        return result

    candidates: set[ipaddress.IPv4Address] = set()
    for adapter in adapters:
        for ip in adapter.ips:
            if not ip.is_IPv4:
                continue
            try:
                address = ipaddress.IPv4Address(ip.ip)
            except ipaddress.AddressValueError:
                continue
            if (
                address.is_private
                and not address.is_loopback
                and not address.is_link_local
                and not address.is_multicast
                and not address.is_unspecified
                and (selected_interface is None or address == selected_interface)
            ):
                candidates.add(address)
    return [address.packed for address in sorted(candidates)]


def _enabled() -> bool:
    value = os.environ.get("SANDBOX_MDNS_ENABLED")
    if value is None:
        value = os.environ.get("SANDBOX_DISCOVERY_ENABLED", "false")
    return value.strip().lower() in {"1", "true", "yes", "on"}


def configured_discovery_hostname() -> str:
    """Return the canonical ``.local`` hostname used by all node interfaces.

    ``SANDBOX_MDNS_HOSTNAME`` is preferred.  The older
    ``SANDBOX_DISCOVERY_HOSTNAME`` remains a fallback for existing installs.
    """
    value = (
        os.environ.get(
            "SANDBOX_MDNS_HOSTNAME",
            os.environ.get("SANDBOX_DISCOVERY_HOSTNAME", socket.gethostname()),
        )
        .strip()
        .rstrip(".")
    )
    try:
        ascii_host = value.encode("idna").decode("ascii").lower()
    except UnicodeError as exc:
        raise ValueError("SANDBOX_MDNS_HOSTNAME must be a valid .local hostname") from exc
    if not ascii_host.endswith(".local"):
        ascii_host = f"{ascii_host}.local"
    labels = ascii_host.removesuffix(".local").split(".")
    if not labels or any(not _DNS_LABEL.fullmatch(label) for label in labels):
        raise ValueError("SANDBOX_MDNS_HOSTNAME must contain valid DNS labels")
    return ascii_host


class SandboxDiscoveryAdvertisement:
    """Advertise non-secret hints; an advertisement never grants node trust."""

    def __init__(self, *, port: int, capabilities: list[str]) -> None:
        self.node_id = os.environ.get("SANDBOX_NODE_ID", "").strip()
        self.host = configured_discovery_hostname()
        self.port = int(port)
        self.capabilities = sorted(set(capabilities) & _ALLOWED_CAPABILITIES)
        self.interface = os.environ.get("SANDBOX_DISCOVERY_INTERFACE", "").strip()
        self._zeroconf: Any = None
        self._service: ServiceInfo | None = None

    def _addresses(self) -> list[bytes]:
        return _lan_addresses(self.interface)

    def start(self) -> None:
        if not self.node_id or not self.node_id.isprintable() or len(self.node_id.encode()) > 128:
            raise ValueError(
                "SANDBOX_NODE_ID must be a stable printable value of at most 128 bytes"
            )
        if not (os.environ.get("SANDBOX_NODE_TOKEN") or os.environ.get("MCP_SANDBOX_TOKEN")):
            raise ValueError("A node bearer token is required when LAN discovery is enabled")
        if not 1 <= self.port <= 65535:
            raise ValueError("Sandbox discovery port must be between 1 and 65535")
        if bool(os.environ.get("SANDBOX_TLS_CERTFILE")) != bool(
            os.environ.get("SANDBOX_TLS_KEYFILE")
        ):
            raise ValueError("Set both SANDBOX_TLS_CERTFILE and SANDBOX_TLS_KEYFILE for HTTPS")
        if self.interface:
            try:
                address = ipaddress.IPv4Address(self.interface)
            except ipaddress.AddressValueError as exc:
                raise ValueError(
                    "SANDBOX_DISCOVERY_INTERFACE must be a private IPv4 address, not an interface name"
                ) from exc
            if not address.is_private or address.is_loopback or address.is_link_local:
                raise ValueError("SANDBOX_DISCOVERY_INTERFACE must be a private LAN IPv4 address")
        addresses = self._addresses()
        if not addresses:
            raise OSError(
                "No private LAN IPv4 address is available; set SANDBOX_DISCOVERY_INTERFACE"
            )

        identity_suffix = hashlib.sha256(self.node_id.encode("utf-8")).hexdigest()[:10]
        host_label = self.host.removesuffix(".local").split(".", 1)[0][:50]
        server_name = f"{host_label}-{identity_suffix}.local."
        scheme = (
            "https"
            if os.environ.get("SANDBOX_TLS_CERTFILE") and os.environ.get("SANDBOX_TLS_KEYFILE")
            else "http"
        )
        self._service = ServiceInfo(
            SERVICE_TYPE,
            f"Trussium-{identity_suffix}.{SERVICE_TYPE}",
            port=self.port,
            properties={
                b"version": b"1",
                b"node_id": self.node_id.encode("utf-8"),
                b"hostname": self.host.encode("ascii"),
                b"capabilities": ",".join(self.capabilities).encode("ascii"),
                b"scheme": scheme.encode("ascii"),
            },
            server=server_name,
            addresses=addresses,
        )
        # Keep Zeroconf's multicast sockets on its normal all-interface setup.
        # Binding the listener to one address can stop mDNS packets from being
        # delivered on macOS/BSD. `self.interface` still scopes the address
        # advertised in the SRV/A record through `_addresses()` above.
        self._zeroconf = Zeroconf(ip_version=IPVersion.V4Only)
        try:
            self._zeroconf.register_service(self._service)
        except ZeroconfError:
            self._zeroconf.close()
            self._zeroconf = None
            self._service = None
            raise

    def refresh(self) -> bool:
        """Publish current LAN addresses while preserving the stable node ID."""
        addresses = self._addresses()
        if not addresses:
            if self._zeroconf is None:
                return False
            self.close()
            return True
        if self._zeroconf is None or self._service is None:
            self.start()
            return True
        if addresses == self._service.addresses:
            return False
        self._service.addresses = addresses
        self._zeroconf.update_service(self._service)
        return True

    def close(self) -> None:
        if self._zeroconf is None:
            return
        try:
            if self._service is not None:
                self._zeroconf.unregister_service(self._service)
        finally:
            self._zeroconf.close()
            self._zeroconf = None
            self._service = None


def configured_advertiser(
    *, port: int = 8080, capabilities: list[str] | None = None
) -> SandboxDiscoveryAdvertisement | None:
    """Return an advertiser only when explicitly enabled; default stays off."""
    if not _enabled():
        return None
    return SandboxDiscoveryAdvertisement(
        port=port,
        capabilities=capabilities or ["mcp", "files", "browser"],
    )
