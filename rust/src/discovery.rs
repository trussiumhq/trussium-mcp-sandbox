//! Optional IPv4 mDNS/DNS-SD advertisement for Sandbox fleet nodes.

use std::{
    collections::BTreeSet,
    env,
    net::{IpAddr, Ipv4Addr},
};

use if_addrs::IfAddr;

pub const SERVICE_TYPE: &str = "_trussium-mcp._tcp.local.";
const ALLOWED_CAPABILITIES: &[&str] = &["mcp", "files", "browser", "desktop"];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServiceAdvertisement {
    pub service_type: String,
    pub instance: String,
    pub host: String,
    pub port: u16,
    pub addresses: Vec<Ipv4Addr>,
    /// When set, constrain mDNS multicast to the interface owning this address.
    pub interface: Option<Ipv4Addr>,
    pub properties: Vec<(String, String)>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscoveryConfig {
    pub node_id: String,
    pub hostname: String,
    pub port: u16,
    pub interface: Option<Ipv4Addr>,
    pub capabilities: Vec<String>,
    pub scheme: String,
}

impl DiscoveryConfig {
    /// Read compatible discovery settings. Returns `None` when discovery is off.
    pub fn from_env(
        port: u16,
        capabilities: &[&str],
        scheme: &str,
    ) -> Result<Option<Self>, String> {
        let enabled_setting = env::var("SANDBOX_MDNS_ENABLED")
            .or_else(|_| env::var("SANDBOX_DISCOVERY_ENABLED"))
            .ok();
        let node_id = env::var("SANDBOX_NODE_ID")
            .unwrap_or_default()
            .trim()
            .to_owned();
        if !discovery_enabled(enabled_setting.as_deref(), !node_id.is_empty())? {
            return Ok(None);
        }
        validate_node_id(&node_id)?;
        if node_token_from_values(
            env::var("SANDBOX_NODE_TOKEN").ok(),
            env::var("MCP_SANDBOX_TOKEN").ok(),
        )
        .is_none()
        {
            return Err("A node bearer token is required when LAN discovery is enabled".into());
        }
        if port == 0 {
            return Err("Sandbox discovery port must be between 1 and 65535".into());
        }
        let hostname = configured_hostname(&node_id);
        validate_hostname(&hostname)?;
        let interface = match env::var("SANDBOX_DISCOVERY_INTERFACE") {
            Ok(raw) if !raw.trim().is_empty() => {
                let address: Ipv4Addr = raw.trim().parse().map_err(|_| "SANDBOX_DISCOVERY_INTERFACE must be a private IPv4 address, not an interface name")?;
                if !is_private_lan(address) {
                    return Err(
                        "SANDBOX_DISCOVERY_INTERFACE must be a private LAN IPv4 address".into(),
                    );
                }
                Some(address)
            }
            _ => None,
        };
        let allowed: BTreeSet<&str> = ALLOWED_CAPABILITIES.iter().copied().collect();
        let capabilities = capabilities
            .iter()
            .copied()
            .filter(|c| allowed.contains(c))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(str::to_owned)
            .collect();
        Ok(Some(Self {
            node_id,
            hostname,
            port,
            interface,
            capabilities,
            scheme: scheme.into(),
        }))
    }

    /// Build the DNS-SD record; callers supply eligible private LAN addresses.
    pub fn advertisement(
        &self,
        mut addresses: Vec<Ipv4Addr>,
    ) -> Result<ServiceAdvertisement, String> {
        addresses.retain(|ip| is_private_lan(*ip));
        addresses.sort_unstable();
        addresses.dedup();
        if addresses.is_empty() {
            return Err(
                "No private LAN IPv4 address is available; set SANDBOX_DISCOVERY_INTERFACE".into(),
            );
        }
        if let Some(interface) = self.interface {
            addresses.retain(|ip| *ip == interface);
        }
        if addresses.is_empty() {
            return Err(
                "No private LAN IPv4 address is available; set SANDBOX_DISCOVERY_INTERFACE".into(),
            );
        }
        let suffix = sha256_hex(self.node_id.as_bytes());
        let suffix = &suffix[..10];
        let label = self
            .hostname
            .strip_suffix(".local")
            .unwrap_or(&self.hostname)
            .split('.')
            .next()
            .unwrap_or("sandbox");
        let host = format!("{}-{suffix}.local.", &label[..label.len().min(50)]);
        let properties = vec![
            ("version".into(), "1".into()),
            ("node_id".into(), self.node_id.clone()),
            ("hostname".into(), self.hostname.clone()),
            ("capabilities".into(), self.capabilities.join(",")),
            ("scheme".into(), self.scheme.clone()),
        ];
        Ok(ServiceAdvertisement {
            service_type: SERVICE_TYPE.into(),
            instance: format!("Trussium-{suffix}.{SERVICE_TYPE}"),
            host,
            port: self.port,
            addresses,
            interface: self.interface,
            properties,
        })
    }
}

pub trait AdvertisementPublisher {
    type Handle;
    fn register(&self, advertisement: &ServiceAdvertisement) -> Result<Self::Handle, String>;
    fn poll(&self, _handle: &Self::Handle) -> Result<(), String> {
        Ok(())
    }
    fn update(
        &self,
        handle: &Self::Handle,
        advertisement: &ServiceAdvertisement,
    ) -> Result<(), String>;
    fn unregister(&self, handle: Self::Handle);
}

/// Production publisher backed by the maintained `mdns-sd` daemon.
/// The daemon owns its worker thread; dropping the handle shuts it down.
pub struct MdnsSdPublisher;

pub struct MdnsSdHandle {
    daemon: mdns_sd::ServiceDaemon,
    fullname: String,
    monitor: Option<mdns_sd::Receiver<mdns_sd::DaemonEvent>>,
}

impl MdnsSdPublisher {
    fn service_info(record: &ServiceAdvertisement) -> Result<mdns_sd::ServiceInfo, String> {
        let addresses = record
            .addresses
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        let properties = record
            .properties
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect::<Vec<_>>();
        mdns_sd::ServiceInfo::new(
            &record.service_type,
            record
                .instance
                .strip_suffix(&format!(".{}", record.service_type))
                .unwrap_or(&record.instance),
            &record.host,
            addresses.as_slice(),
            record.port,
            properties.as_slice(),
        )
        .map_err(|error| format!("mDNS service record invalid: {error}"))
    }
}

impl AdvertisementPublisher for MdnsSdPublisher {
    type Handle = MdnsSdHandle;

    fn register(&self, advertisement: &ServiceAdvertisement) -> Result<Self::Handle, String> {
        let daemon = mdns_sd::ServiceDaemon::new().map_err(|e| format!("mDNS unavailable: {e}"))?;
        // `register` only queues work. Subscribe before configuring or registering so
        // asynchronous socket and multicast errors are not silently lost.
        let monitor = match daemon.monitor() {
            Ok(receiver) => Some(receiver),
            Err(error) => {
                eprintln!("LAN mDNS event monitoring is unavailable: {error}");
                None
            }
        };
        if let Err(error) = configure_daemon_interface(&daemon, advertisement.interface) {
            let _ = daemon.shutdown();
            return Err(error);
        }
        let info = match Self::service_info(advertisement) {
            Ok(info) => info,
            Err(error) => {
                let _ = daemon.shutdown();
                return Err(error);
            }
        };
        let fullname = info.get_fullname().to_owned();
        if let Err(error) = daemon.register(info) {
            let _ = daemon.shutdown();
            return Err(format!("mDNS registration failed: {error}"));
        }
        eprintln!(
            "LAN mDNS registration queued for {fullname}; waiting for a multicast announcement"
        );
        Ok(MdnsSdHandle {
            daemon,
            fullname,
            monitor,
        })
    }

    fn update(
        &self,
        handle: &Self::Handle,
        advertisement: &ServiceAdvertisement,
    ) -> Result<(), String> {
        drain_daemon_events(&handle.fullname, handle.monitor.as_ref())?;
        configure_daemon_interface(&handle.daemon, advertisement.interface)?;
        let info = Self::service_info(advertisement)?;
        handle
            .daemon
            .register(info)
            .map_err(|e| format!("mDNS refresh failed: {e}"))
    }

    fn poll(&self, handle: &Self::Handle) -> Result<(), String> {
        drain_daemon_events(&handle.fullname, handle.monitor.as_ref())
    }

    fn unregister(&self, handle: Self::Handle) {
        let _ = drain_daemon_events(&handle.fullname, handle.monitor.as_ref());
        let _ = handle.daemon.unregister(&handle.fullname);
        let _ = handle.daemon.shutdown();
    }
}

/// Process a bounded number of asynchronous daemon events on the periodic refresh
/// path. Never block the Sandbox request loop waiting for a multicast response.
fn drain_daemon_events(
    fullname: &str,
    monitor: Option<&mdns_sd::Receiver<mdns_sd::DaemonEvent>>,
) -> Result<(), String> {
    let Some(monitor) = monitor else {
        return Ok(());
    };
    for _ in 0..100 {
        match monitor.try_recv() {
            Ok(event) => {
                if let mdns_sd::DaemonEvent::Error(error) = &event {
                    return Err(format!("LAN mDNS daemon error: {error}"));
                }
                if let Some(message) = describe_daemon_event(event, fullname) {
                    eprintln!("{message}");
                }
            }
            Err(mdns_sd::TryRecvError::Empty) => break,
            Err(mdns_sd::TryRecvError::Disconnected) => {
                return Err("LAN mDNS event monitor disconnected".into());
            }
        }
    }
    Ok(())
}

fn describe_daemon_event(event: mdns_sd::DaemonEvent, fullname: &str) -> Option<String> {
    match event {
        mdns_sd::DaemonEvent::Error(error) => Some(format!("LAN mDNS daemon error: {error}")),
        mdns_sd::DaemonEvent::Announce(service, interface)
            if service.eq_ignore_ascii_case(fullname) =>
        {
            Some(format!(
                "LAN mDNS service {service} announced on interface {interface}"
            ))
        }
        mdns_sd::DaemonEvent::NameChange(change) => Some(format!(
            "LAN mDNS name conflict on interface {}: {} changed to {}",
            change.intf_name, change.original, change.new_name
        )),
        _ => None,
    }
}

fn configure_daemon_interface(
    daemon: &mdns_sd::ServiceDaemon,
    interface: Option<Ipv4Addr>,
) -> Result<(), String> {
    daemon
        .disable_interface(mdns_sd::IfKind::All)
        .and_then(|()| match interface {
            Some(address) => daemon.enable_interface(IpAddr::V4(address)),
            None => daemon.enable_interface(mdns_sd::IfKind::All),
        })
        .map_err(|error| match interface {
            Some(address) => {
                format!("Could not restrict mDNS to interface {address}: {error}")
            }
            None => format!("Could not enable mDNS interfaces: {error}"),
        })
}

/// Lifecycle wrapper. The application can supply an mdns-sd-backed publisher;
/// startup failure is returned so callers can log and continue serving HTTP.
pub struct Advertiser<P: AdvertisementPublisher> {
    publisher: P,
    handle: Option<P::Handle>,
    current: Option<ServiceAdvertisement>,
}
impl<P: AdvertisementPublisher> Advertiser<P> {
    pub fn new(publisher: P) -> Self {
        Self {
            publisher,
            handle: None,
            current: None,
        }
    }
    pub fn start(
        &mut self,
        config: &DiscoveryConfig,
        addresses: Vec<Ipv4Addr>,
    ) -> Result<(), String> {
        let record = config.advertisement(addresses)?;
        let handle = self.publisher.register(&record)?;
        self.current = Some(record);
        self.handle = Some(handle);
        Ok(())
    }
    pub fn refresh(
        &mut self,
        config: &DiscoveryConfig,
        addresses: Vec<Ipv4Addr>,
    ) -> Result<bool, String> {
        let next = match config.advertisement(addresses) {
            Ok(record) => record,
            Err(error) if error.starts_with("No private LAN IPv4 address") => {
                if let Some(handle) = self.handle.take() {
                    self.publisher.unregister(handle);
                    self.current = None;
                    return Ok(true);
                }
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        if self.handle.is_none() {
            self.handle = Some(self.publisher.register(&next)?);
            self.current = Some(next);
            return Ok(true);
        }
        if let Err(error) = self.publisher.poll(self.handle.as_ref().unwrap()) {
            if let Some(handle) = self.handle.take() {
                self.publisher.unregister(handle);
            }
            self.current = None;
            return Err(error);
        }
        if self.current.as_ref() == Some(&next) {
            return Ok(false);
        }
        if let Err(error) = self.publisher.update(self.handle.as_ref().unwrap(), &next) {
            if let Some(handle) = self.handle.take() {
                self.publisher.unregister(handle);
            }
            self.current = None;
            return Err(error);
        }
        self.current = Some(next);
        Ok(true)
    }
    pub fn close(&mut self) {
        if let Some(handle) = self.handle.take() {
            self.publisher.unregister(handle);
        }
        self.current = None;
    }
}

/// Opt-in LAN advertiser ready for direct use by the server lifecycle.
/// Callers should log `start` errors and continue serving HTTP.
pub struct LanAdvertiser {
    config: DiscoveryConfig,
    inner: Advertiser<MdnsSdPublisher>,
}

impl LanAdvertiser {
    /// `Ok(None)` means mDNS is disabled; configuration errors are returned.
    pub fn from_env(
        port: u16,
        capabilities: &[&str],
        scheme: &str,
    ) -> Result<Option<Self>, String> {
        Ok(
            DiscoveryConfig::from_env(port, capabilities, scheme)?.map(|config| Self {
                config,
                inner: Advertiser::new(MdnsSdPublisher),
            }),
        )
    }

    pub fn start(&mut self) -> Result<(), String> {
        self.inner
            .start(&self.config, resolve_addresses(self.config.interface)?)
    }

    /// Refreshes changed addresses, returning whether a DNS-SD update occurred.
    pub fn refresh(&mut self) -> Result<bool, String> {
        let addresses = match resolve_addresses(self.config.interface) {
            Ok(addresses) => addresses,
            Err(error) => {
                eprintln!("LAN address resolution failed; withdrawing advertisement ({error})");
                Vec::new()
            }
        };
        self.inner.refresh(&self.config, addresses)
    }

    pub fn close(&mut self) {
        self.inner.close();
    }
}

fn resolve_addresses(interface: Option<Ipv4Addr>) -> Result<Vec<Ipv4Addr>, String> {
    let interfaces = if_addrs::get_if_addrs()
        .map_err(|e| format!("Could not enumerate local network interfaces: {e}"))?;
    let addresses = interfaces
        .into_iter()
        .filter_map(|interface| match interface.addr {
            IfAddr::V4(address) => Some((
                interface.oper_status == if_addrs::IfOperStatus::Up && !interface.is_p2p,
                address.ip,
            )),
            IfAddr::V6(_) => None,
        });
    Ok(select_lan_addresses(interface, addresses))
}

fn select_lan_addresses(
    interface: Option<Ipv4Addr>,
    addresses: impl IntoIterator<Item = (bool, Ipv4Addr)>,
) -> Vec<Ipv4Addr> {
    let mut selected: Vec<_> = addresses
        .into_iter()
        .filter_map(|(is_usable, address)| is_usable.then_some(address))
        .filter(|address| is_private_lan(*address))
        .filter(|address| interface.is_none_or(|wanted| *address == wanted))
        .collect();
    selected.sort_unstable();
    selected.dedup();
    selected
}

fn validate_node_id(value: &str) -> Result<(), String> {
    if value.is_empty() || value.len() > 128 || !value.chars().all(|c| !c.is_control()) {
        return Err("SANDBOX_NODE_ID must be a stable printable value of at most 128 bytes".into());
    }
    Ok(())
}
fn discovery_enabled(setting: Option<&str>, has_node_id: bool) -> Result<bool, String> {
    Ok(discovery_disabled_reason(setting, has_node_id)?.is_none())
}

/// Explain why discovery is not active without exposing credentials.
/// A configured fleet node advertises automatically unless explicitly disabled;
/// standalone servers stay quiet unless discovery is explicitly enabled.
pub fn discovery_disabled_reason(
    setting: Option<&str>,
    has_node_id: bool,
) -> Result<Option<&'static str>, String> {
    match setting.map(|value| value.trim().to_ascii_lowercase()) {
        Some(value) => match value.as_str() {
            "1" | "true" | "yes" | "on" => Ok(None),
            "0" | "false" | "no" | "off" | "" => {
                Ok(Some("disabled by the discovery environment setting"))
            }
            _ => Err("SANDBOX_MDNS_ENABLED must be true or false".into()),
        },
        None if has_node_id => Ok(None),
        None => Ok(Some(
            "SANDBOX_NODE_ID is not configured; standalone servers do not advertise",
        )),
    }
}
fn validate_hostname(value: &str) -> Result<(), String> {
    let stem = value.strip_suffix(".local").unwrap_or("");
    if value.len() > 253
        || stem.is_empty()
        || stem.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || !label.as_bytes()[0].is_ascii_alphanumeric()
                || !label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err("SANDBOX_MDNS_HOSTNAME must contain valid DNS labels".into());
    }
    Ok(())
}
fn node_token_from_values(primary: Option<String>, fallback: Option<String>) -> Option<String> {
    primary
        .filter(|token| !token.trim().is_empty())
        .or_else(|| fallback.filter(|token| !token.trim().is_empty()))
}
fn is_private_lan(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    (a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168))
        && !ip.is_loopback()
        && !ip.is_multicast()
        && !ip.is_unspecified()
}
fn system_hostname() -> String {
    env::var("HOSTNAME")
        .or_else(|_| env::var("COMPUTERNAME"))
        .or_else(|_| sysinfo::System::host_name().ok_or(env::VarError::NotPresent))
        .unwrap_or_else(|_| "localhost".into())
}
/// Resolve one operator-facing hostname for both DNS-SD and authenticated
/// `/node/info`. Some launch environments expose `localhost` as HOSTNAME even
/// though the Sandbox has a stable node ID and a usable LAN DNS-SD target.
pub fn configured_hostname(node_id: &str) -> String {
    let configured = env::var("SANDBOX_MDNS_HOSTNAME")
        .or_else(|_| env::var("SANDBOX_DISCOVERY_HOSTNAME"))
        .ok()
        .filter(|value| !value.trim().is_empty());
    effective_hostname(configured.as_deref(), &system_hostname(), node_id)
}

fn effective_hostname(configured: Option<&str>, system: &str, node_id: &str) -> String {
    let system = system.trim().trim_end_matches('.');
    let system_is_loopback = is_loopback_hostname(system);
    let configured = configured
        .map(str::trim)
        .filter(|value| !value.is_empty() && !is_loopback_hostname(value));
    let selected = configured.unwrap_or(if system_is_loopback { node_id } else { system });
    let hostname = selected.trim_end_matches('.').to_ascii_lowercase();
    if hostname.ends_with(".local") {
        hostname
    } else {
        format!("{hostname}.local")
    }
}

fn is_loopback_hostname(value: &str) -> bool {
    matches!(
        value
            .trim()
            .trim_end_matches('.')
            .to_ascii_lowercase()
            .as_str(),
        "localhost" | "localhost.local" | "localhost.localdomain"
    )
}
fn sha256_hex(input: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(input)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_hostname_uses_node_id_when_system_reports_loopback() {
        assert_eq!(
            effective_hostname(None, "localhost", "worker-1"),
            "worker-1.local"
        );
        assert_eq!(
            effective_hostname(None, "localhost.local.", "worker-1"),
            "worker-1.local"
        );
        assert_eq!(
            effective_hostname(Some("localhost"), "localhost", "worker-1"),
            "worker-1.local"
        );
        assert_eq!(
            effective_hostname(Some("localhost.local."), "localhost", "worker-1"),
            "worker-1.local"
        );
        assert_eq!(
            effective_hostname(Some("localhost"), "worker-1-host", "worker-1"),
            "worker-1-host.local"
        );
    }

    #[test]
    fn configured_hostname_preserves_explicit_and_real_system_names() {
        assert_eq!(
            effective_hostname(Some("desk.local."), "localhost", "worker-1"),
            "desk.local"
        );
        assert_eq!(
            effective_hostname(None, "studio-mac.local.", "worker-1"),
            "studio-mac.local"
        );
    }

    #[derive(Default)]
    struct FakeEvents {
        registered: Vec<ServiceAdvertisement>,
        updated: Vec<ServiceAdvertisement>,
        unregistered: usize,
        poll_error: bool,
    }

    struct FakePublisher(std::sync::Arc<std::sync::Mutex<FakeEvents>>);

    impl FakePublisher {
        fn new() -> (Self, std::sync::Arc<std::sync::Mutex<FakeEvents>>) {
            let events = std::sync::Arc::new(std::sync::Mutex::new(FakeEvents::default()));
            (Self(events.clone()), events)
        }
    }

    impl AdvertisementPublisher for FakePublisher {
        type Handle = usize;

        fn register(&self, record: &ServiceAdvertisement) -> Result<Self::Handle, String> {
            let mut events = self.0.lock().unwrap();
            events.registered.push(record.clone());
            Ok(events.registered.len())
        }
        fn update(
            &self,
            _handle: &Self::Handle,
            record: &ServiceAdvertisement,
        ) -> Result<(), String> {
            self.0.lock().unwrap().updated.push(record.clone());
            Ok(())
        }
        fn poll(&self, _handle: &Self::Handle) -> Result<(), String> {
            let mut events = self.0.lock().unwrap();
            if std::mem::take(&mut events.poll_error) {
                Err("simulated mDNS daemon failure".into())
            } else {
                Ok(())
            }
        }
        fn unregister(&self, _handle: Self::Handle) {
            self.0.lock().unwrap().unregistered += 1;
        }
    }

    #[test]
    fn advertiser_withdraws_on_address_loss_and_reregisters_on_recovery() {
        let (publisher, events) = FakePublisher::new();
        let mut advertiser = Advertiser::new(publisher);
        let config = DiscoveryConfig {
            node_id: "node-stable".into(),
            hostname: "worker.local".into(),
            port: 8080,
            interface: None,
            capabilities: vec!["mcp".into()],
            scheme: "http".into(),
        };
        let old_ip = Ipv4Addr::new(192, 168, 1, 10);
        let changed_ip = Ipv4Addr::new(192, 168, 1, 11);

        advertiser.start(&config, vec![old_ip]).unwrap();
        assert!(advertiser.refresh(&config, vec![changed_ip]).unwrap());
        assert_eq!(
            events.lock().unwrap().updated[0].addresses,
            vec![changed_ip]
        );

        assert!(advertiser.refresh(&config, vec![]).unwrap());
        assert_eq!(events.lock().unwrap().unregistered, 1);
        assert!(!advertiser.refresh(&config, vec![]).unwrap());

        assert!(advertiser.refresh(&config, vec![changed_ip]).unwrap());
        let events = events.lock().unwrap();
        assert_eq!(events.registered.len(), 2);
        assert_eq!(events.registered[0].instance, events.registered[1].instance);
        assert_eq!(events.registered[0].host, events.registered[1].host);
        assert_eq!(events.registered[1].addresses, vec![changed_ip]);
    }

    #[test]
    fn advertiser_discards_failed_registration_handle_and_retries_same_address() {
        let (publisher, events) = FakePublisher::new();
        let mut advertiser = Advertiser::new(publisher);
        let config = DiscoveryConfig {
            node_id: "node-retry".into(),
            hostname: "worker.local".into(),
            port: 8080,
            interface: None,
            capabilities: vec!["mcp".into()],
            scheme: "http".into(),
        };
        let address = Ipv4Addr::new(192, 168, 1, 10);

        advertiser.start(&config, vec![address]).unwrap();
        events.lock().unwrap().poll_error = true;
        assert_eq!(
            advertiser.refresh(&config, vec![address]),
            Err("simulated mDNS daemon failure".into())
        );
        assert_eq!(events.lock().unwrap().unregistered, 1);

        assert!(advertiser.refresh(&config, vec![address]).unwrap());
        let events = events.lock().unwrap();
        assert_eq!(events.registered.len(), 2);
        assert_eq!(events.registered[0], events.registered[1]);
    }

    #[test]
    fn duplicate_hostnames_get_distinct_stable_dns_sd_identities() {
        let first = DiscoveryConfig {
            node_id: "worker-a".into(),
            hostname: "worker.local".into(),
            port: 8080,
            interface: None,
            capabilities: vec!["mcp".into(), "files".into()],
            scheme: "http".into(),
        };
        let second = DiscoveryConfig {
            node_id: "worker-b".into(),
            ..first.clone()
        };
        let address = Ipv4Addr::new(192, 168, 2, 102);
        let first_record = first.advertisement(vec![address]).unwrap();
        let second_record = second.advertisement(vec![address]).unwrap();
        let refreshed_first = first
            .advertisement(vec![Ipv4Addr::new(192, 168, 2, 103)])
            .unwrap();

        assert_ne!(first_record.instance, second_record.instance);
        assert_ne!(first_record.host, second_record.host);
        assert_eq!(first_record.host, refreshed_first.host);
        assert_eq!(first_record.instance, refreshed_first.instance);
        assert_eq!(first_record.properties, refreshed_first.properties);
        assert_eq!(first_record.addresses, vec![address]);
        assert_eq!(
            refreshed_first.addresses,
            vec![Ipv4Addr::new(192, 168, 2, 103)]
        );
        assert!(
            first_record
                .properties
                .iter()
                .any(|(key, value)| { key == "node_id" && value == "worker-a" })
        );
        assert!(
            second_record
                .properties
                .iter()
                .any(|(key, value)| { key == "node_id" && value == "worker-b" })
        );
    }

    #[test]
    fn record_has_compatible_non_secret_metadata() {
        let config = DiscoveryConfig {
            node_id: "node-1".into(),
            hostname: "worker.local".into(),
            port: 8080,
            interface: None,
            capabilities: vec!["browser".into(), "mcp".into()],
            scheme: "http".into(),
        };
        let record = config
            .advertisement(vec![Ipv4Addr::new(192, 168, 1, 9), Ipv4Addr::LOCALHOST])
            .unwrap();
        assert_eq!(record.service_type, SERVICE_TYPE);
        assert!(record.instance.starts_with("Trussium-"));
        assert_eq!(
            record.host,
            format!("worker-{}.local.", &sha256_hex(b"node-1")[..10])
        );
        assert_eq!(record.addresses, vec![Ipv4Addr::new(192, 168, 1, 9)]);
        assert_eq!(record.interface, None);
        assert!(record.properties.iter().all(|(k, _)| !matches!(
            k.as_str(),
            "token"
                | "bearer_token"
                | "approval_secret"
                | "workspace"
                | "workspace_root"
                | "sandbox_node_token"
        )));
        assert_eq!(
            record
                .properties
                .iter()
                .map(|(key, _)| key.as_str())
                .collect::<BTreeSet<_>>(),
            ["capabilities", "hostname", "node_id", "scheme", "version"]
                .into_iter()
                .collect()
        );
    }

    #[test]
    fn record_converts_to_valid_dns_sd_service_info() {
        let config = DiscoveryConfig {
            node_id: "node-1".into(),
            hostname: "worker.local".into(),
            port: 8080,
            interface: None,
            capabilities: vec!["mcp".into(), "files".into()],
            scheme: "http".into(),
        };
        let record = config
            .advertisement(vec![Ipv4Addr::new(192, 168, 1, 9)])
            .unwrap();
        let info = MdnsSdPublisher::service_info(&record).unwrap();
        assert_eq!(info.get_fullname(), record.instance);
        assert_eq!(info.get_port(), 8080);
    }

    #[test]
    fn daemon_event_reporting_only_confirms_matching_service_announcements() {
        let expected = "Trussium-abc._trussium-mcp._tcp.local.";
        assert_eq!(
            describe_daemon_event(
                mdns_sd::DaemonEvent::Announce(
                    expected.to_owned(),
                    "sandbox.local.:en0".to_owned()
                ),
                expected
            ),
            Some(format!(
                "LAN mDNS service {expected} announced on interface sandbox.local.:en0"
            ))
        );
        assert_eq!(
            describe_daemon_event(
                mdns_sd::DaemonEvent::Announce(
                    "another._trussium-mcp._tcp.local.".to_owned(),
                    "en0".to_owned()
                ),
                expected
            ),
            None
        );
    }

    #[test]
    fn daemon_event_reporting_surfaces_async_multicast_errors() {
        let error =
            mdns_sd::DaemonEvent::Error(mdns_sd::Error::Msg("multicast not permitted".to_owned()));
        assert_eq!(
            describe_daemon_event(error, "ignored"),
            Some("LAN mDNS daemon error: multicast not permitted".to_owned())
        );
    }

    #[test]
    fn explicit_interface_is_kept_in_advertisement() {
        let interface = Ipv4Addr::new(10, 2, 3, 4);
        let config = DiscoveryConfig {
            node_id: "node-1".into(),
            hostname: "worker.local".into(),
            port: 8080,
            interface: Some(interface),
            capabilities: vec!["mcp".into()],
            scheme: "http".into(),
        };
        let record = config.advertisement(vec![interface]).unwrap();
        assert_eq!(record.interface, Some(interface));
        assert_eq!(record.addresses, vec![interface]);
    }
    #[test]
    fn host_and_private_address_validation() {
        assert!(validate_hostname("good.local").is_ok());
        assert!(validate_hostname("bad_name.local").is_err());
        assert!(validate_hostname(&format!("{}.local", "a.".repeat(126) + "a")).is_err());
        assert!(is_private_lan(Ipv4Addr::new(10, 2, 3, 4)));
        assert!(!is_private_lan(Ipv4Addr::new(169, 254, 1, 2)));
        assert!(!is_private_lan(Ipv4Addr::LOCALHOST));
    }

    #[test]
    fn lan_addresses_are_selected_without_hostname_dns() {
        assert_eq!(
            select_lan_addresses(
                None,
                [
                    (true, Ipv4Addr::LOCALHOST),
                    (true, Ipv4Addr::new(192, 168, 2, 108)),
                    (true, Ipv4Addr::new(10, 1, 2, 3)),
                    (true, Ipv4Addr::new(8, 8, 8, 8)),
                    (true, Ipv4Addr::new(192, 168, 2, 108)),
                    (false, Ipv4Addr::new(192, 168, 2, 109)),
                ]
            ),
            [Ipv4Addr::new(10, 1, 2, 3), Ipv4Addr::new(192, 168, 2, 108)]
        );
        assert_eq!(
            select_lan_addresses(
                Some(Ipv4Addr::new(192, 168, 2, 108)),
                [
                    (true, Ipv4Addr::new(192, 168, 2, 108)),
                    (true, Ipv4Addr::new(192, 168, 2, 109))
                ]
            ),
            [Ipv4Addr::new(192, 168, 2, 108)]
        );
        assert!(
            select_lan_addresses(
                Some(Ipv4Addr::new(192, 168, 2, 200)),
                [(true, Ipv4Addr::new(192, 168, 2, 108))]
            )
            .is_empty()
        );
    }

    #[test]
    fn token_falls_back_when_primary_is_empty() {
        assert_eq!(
            node_token_from_values(Some("  ".into()), Some("fallback".into())),
            Some("fallback".into())
        );
        assert_eq!(
            node_token_from_values(Some("primary".into()), Some("fallback".into())),
            Some("primary".into())
        );
        assert_eq!(node_token_from_values(None, Some(" ".into())), None);
    }

    #[test]
    fn fleet_discovery_defaults_on_but_can_be_disabled() {
        assert!(discovery_enabled(None, true).unwrap());
        assert!(!discovery_enabled(None, false).unwrap());
        assert!(!discovery_enabled(Some("false"), true).unwrap());
        assert!(discovery_enabled(Some("true"), false).unwrap());
        assert!(discovery_enabled(Some("not-a-bool"), true).is_err());
    }

    #[test]
    fn disabled_discovery_explains_standalone_and_explicit_off_states() {
        assert_eq!(
            discovery_disabled_reason(None, false).unwrap(),
            Some("SANDBOX_NODE_ID is not configured; standalone servers do not advertise")
        );
        assert_eq!(
            discovery_disabled_reason(Some("false"), true).unwrap(),
            Some("disabled by the discovery environment setting")
        );
        assert_eq!(discovery_disabled_reason(None, true).unwrap(), None);
    }
}
