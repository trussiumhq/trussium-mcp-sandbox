"""Optional mDNS/DNS-SD advertisement for explicitly configured fleet nodes."""

from __future__ import annotations

import ipaddress
import os
import re
import socket

from zeroconf import ServiceInfo, Zeroconf

SERVICE_TYPE = "_trussium-mcp._tcp.local."
_DNS_LABEL = re.compile(r"^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$", re.IGNORECASE)


def _lan_addresses(interface: str = "") -> list[str]:
    """Return usable private addresses to publish in the service's A/AAAA records."""
    candidates: list[str] = []
    if interface:
        candidates.append(str(ipaddress.ip_address(interface)))
    else:
        try:
            for family, _socktype, _protocol, _canonical, sockaddr in socket.getaddrinfo(
                socket.gethostname(), None, type=socket.SOCK_STREAM
            ):
                if family in {socket.AF_INET, socket.AF_INET6}:
                    candidates.append(str(sockaddr[0]).split("%", 1)[0])
        except OSError:
            pass

    addresses = []
    for candidate in candidates:
        try:
            address = ipaddress.ip_address(candidate)
        except ValueError:
            continue
        if address.is_private and not (
            address.is_loopback
            or address.is_link_local
            or address.is_multicast
            or address.is_unspecified
        ):
            addresses.append(str(address))
    return sorted(set(addresses))


def discovery_enabled() -> bool:
    return os.environ.get("SANDBOX_DISCOVERY_ENABLED", "false").strip().lower() in {
        "1",
        "true",
        "yes",
        "on",
    }


class SandboxDiscoveryAdvertisement:
    """Advertise non-secret node metadata; never grants trust or access."""

    def __init__(self, *, port: int, capabilities: list[str]) -> None:
        self.node_id = os.environ.get("SANDBOX_NODE_ID", "").strip()
        self.host = (
            os.environ.get("SANDBOX_DISCOVERY_HOSTNAME", socket.gethostname()).strip().rstrip(".")
        )
        self.port = port
        self.capabilities = sorted(set(capabilities))
        self.interface = os.environ.get("SANDBOX_DISCOVERY_INTERFACE", "").strip()
        self._zeroconf: Zeroconf | None = None
        self._service: ServiceInfo | None = None

    def start(self) -> None:
        if not self.node_id:
            raise ValueError("SANDBOX_NODE_ID is required when LAN discovery is enabled")
        if not (os.environ.get("SANDBOX_NODE_TOKEN") or os.environ.get("MCP_SANDBOX_TOKEN")):
            raise ValueError("A node bearer token is required when LAN discovery is enabled")
        if not self.host:
            raise ValueError("SANDBOX_DISCOVERY_HOSTNAME must not be empty")
        if bool(os.environ.get("SANDBOX_TLS_CERTFILE")) != bool(
            os.environ.get("SANDBOX_TLS_KEYFILE")
        ):
            raise ValueError("Set both SANDBOX_TLS_CERTFILE and SANDBOX_TLS_KEYFILE for HTTPS")
        interfaces = None
        if self.interface:
            parsed_interface = ipaddress.ip_address(self.interface)
            if (
                parsed_interface.is_loopback
                or parsed_interface.is_link_local
                or not parsed_interface.is_private
            ):
                raise ValueError("SANDBOX_DISCOVERY_INTERFACE must be a private LAN IP address")
            interfaces = [str(parsed_interface)]
        if not _DNS_LABEL.fullmatch(self.node_id):
            raise ValueError("SANDBOX_NODE_ID must be a valid single DNS label of at most 63 bytes")

        hostname = self.host if self.host.endswith(".local") else f"{self.host}.local"
        labels = hostname.removesuffix(".local").split(".")
        if not labels or any(not _DNS_LABEL.fullmatch(label) for label in labels):
            raise ValueError(
                "SANDBOX_DISCOVERY_HOSTNAME must contain valid DNS labels and end in .local"
            )
        addresses = _lan_addresses(self.interface)
        if not addresses:
            raise ValueError(
                "No private LAN address is available for discovery; set SANDBOX_DISCOVERY_INTERFACE"
            )
        name = f"{self.node_id}.{SERVICE_TYPE}"
        self._service = ServiceInfo(
            SERVICE_TYPE,
            name,
            port=self.port,
            properties={
                "version": b"1",
                "node_id": self.node_id.encode("utf-8"),
                "capabilities": ",".join(self.capabilities).encode("utf-8"),
                "scheme": (
                    b"https"
                    if os.environ.get("SANDBOX_TLS_CERTFILE")
                    and os.environ.get("SANDBOX_TLS_KEYFILE")
                    else b"http"
                ),
            },
            server=f"{hostname}.",
            addresses=addresses,
        )
        self._zeroconf = Zeroconf(interfaces=interfaces) if interfaces else Zeroconf()
        try:
            self._zeroconf.register_service(self._service)
        except Exception:
            self._zeroconf.close()
            self._zeroconf = None
            self._service = None
            raise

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
    *, port: int, capabilities: list[str]
) -> SandboxDiscoveryAdvertisement | None:
    """Return an advertiser only when explicitly enabled for a named node."""
    if not discovery_enabled():
        return None
    return SandboxDiscoveryAdvertisement(port=port, capabilities=capabilities)
