use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::dns::{parse_server, validate_hostname};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IpVersion {
    Ipv4,
    Ipv6,
    #[default]
    Dual,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_hostname")]
    pub hostname: String,
    #[serde(default)]
    pub ip_version: IpVersion,
    #[serde(default = "default_ipv6_probe_host")]
    pub ipv6_probe_host: String,
    #[serde(default = "default_ipv6_probe_timeout_ms")]
    pub ipv6_probe_timeout_ms: u64,
    #[serde(default)]
    pub ipv6_probe_command: Option<PathBuf>,
    pub dns_servers: Vec<String>,
    #[serde(default = "default_interval")]
    pub interval_secs: u64,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default = "default_selected_ips")]
    pub selected_ips: usize,
    #[serde(default = "default_min_update_interval")]
    pub min_update_interval_secs: u64,
    #[serde(default)]
    pub allow_non_global: bool,
    #[serde(default)]
    pub allow_external_conflicts: bool,
    #[serde(default = "default_flush_dns_cache")]
    pub flush_dns_cache: bool,
    #[serde(default)]
    pub hosts_path: Option<PathBuf>,
    #[serde(default)]
    pub log_path: Option<PathBuf>,
    #[serde(default = "default_backup_count")]
    pub backup_count: usize,
    #[serde(default)]
    pub verbose: bool,
}

fn default_hostname() -> String {
    "github.com".to_string()
}
fn default_interval() -> u64 {
    60
}
fn default_timeout_ms() -> u64 {
    2000
}
fn default_selected_ips() -> usize {
    2
}
fn default_min_update_interval() -> u64 {
    300
}
fn default_backup_count() -> usize {
    3
}
fn default_flush_dns_cache() -> bool {
    true
}
fn default_ipv6_probe_host() -> String {
    "aliyun.com".to_string()
}
fn default_ipv6_probe_timeout_ms() -> u64 {
    2000
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("cannot read config {}: {e}", path.display()))?;
        let mut config: Self =
            toml::from_str(&text).map_err(|e| format!("invalid config {}: {e}", path.display()))?;
        config.normalize_and_validate()?;
        Ok(config)
    }

    fn normalize_and_validate(&mut self) -> Result<(), String> {
        self.hostname = self.hostname.trim_end_matches('.').to_ascii_lowercase();
        validate_hostname(&self.hostname)?;
        self.ipv6_probe_host = self.ipv6_probe_host.trim_end_matches('.').to_string();
        validate_probe_host(&self.ipv6_probe_host)?;
        if !(100..=15_000).contains(&self.ipv6_probe_timeout_ms) {
            return Err("ipv6_probe_timeout_ms must be between 100 and 15000".into());
        }

        if self.dns_servers.is_empty() || self.dns_servers.len() > 16 {
            return Err("dns_servers must contain between 1 and 16 servers".into());
        }
        let mut seen = std::collections::HashSet::new();
        for raw in &self.dns_servers {
            let server = parse_server(raw)?;
            if !seen.insert((server.protocol, server.address)) {
                return Err(format!("duplicate DNS server: {raw}"));
            }
        }
        if !(10..=86_400).contains(&self.interval_secs) {
            return Err("interval_secs must be between 10 and 86400".into());
        }
        if !(100..=15_000).contains(&self.timeout_ms) {
            return Err("timeout_ms must be between 100 and 15000".into());
        }
        if !(1..=4).contains(&self.selected_ips) {
            return Err("selected_ips must be between 1 and 4".into());
        }
        if self.min_update_interval_secs > 86_400 {
            return Err("min_update_interval_secs must be between 0 and 86400".into());
        }
        if self.backup_count > 20 {
            return Err("backup_count must be between 0 and 20".into());
        }
        Ok(())
    }

    pub fn timeout(&self) -> Duration {
        Duration::from_millis(self.timeout_ms)
    }

    pub fn ipv6_probe_timeout(&self) -> Duration {
        Duration::from_millis(self.ipv6_probe_timeout_ms)
    }

    pub fn interval(&self) -> Duration {
        Duration::from_secs(self.interval_secs)
    }

    pub fn hosts_path(&self) -> PathBuf {
        self.hosts_path.clone().unwrap_or_else(default_hosts_path)
    }
}

fn validate_probe_host(host: &str) -> Result<(), String> {
    if host.parse::<std::net::IpAddr>().is_ok() {
        Ok(())
    } else {
        validate_hostname(host)
    }
}

pub fn default_config_path() -> PathBuf {
    #[cfg(windows)]
    {
        let base = env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        base.join("ghar").join("config.toml")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/etc/ghar/config.toml")
    }
}

pub fn default_hosts_path() -> PathBuf {
    #[cfg(windows)]
    {
        let root = env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        root.join("System32")
            .join("drivers")
            .join("etc")
            .join("hosts")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/etc/hosts")
    }
}

#[derive(Debug, Deserialize)]
pub struct CleanupSettings {
    #[serde(default)]
    pub hosts_path: Option<PathBuf>,
    #[serde(default = "default_backup_count")]
    pub backup_count: usize,
    #[serde(flatten)]
    other: toml::Table,
}

const KNOWN_CONFIG_KEYS: &[&str] = &[
    "hostname",
    "ip_version",
    "ipv6_probe_host",
    "ipv6_probe_timeout_ms",
    "ipv6_probe_command",
    "dns_servers",
    "interval_secs",
    "timeout_ms",
    "selected_ips",
    "min_update_interval_secs",
    "allow_non_global",
    "allow_external_conflicts",
    "flush_dns_cache",
    "hosts_path",
    "log_path",
    "backup_count",
    "verbose",
];

impl CleanupSettings {
    /// Removal must remain possible when DNS settings are invalid. Missing
    /// files are only accepted for an implicit default configuration path.
    pub fn load(path: &Path, allow_missing: bool) -> Result<Self, String> {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|e| {
                format!(
                    "cannot read hosts cleanup settings from {}: {e}",
                    path.display()
                )
            }),
            Err(error) if allow_missing && error.kind() == std::io::ErrorKind::NotFound => {
                Ok(Self {
                    hosts_path: None,
                    backup_count: 3,
                    other: toml::Table::new(),
                })
            }
            Err(error) => Err(format!("cannot read config {}: {error}", path.display())),
        }
    }

    fn parse(text: &str) -> Result<Self, String> {
        let settings: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        if let Some(key) = settings
            .other
            .keys()
            .find(|key| !KNOWN_CONFIG_KEYS.contains(&key.as_str()))
        {
            return Err(format!("unknown configuration field: {key}"));
        }
        if settings.backup_count > 20 {
            return Err("backup_count must be between 0 and 20".into());
        }
        Ok(settings)
    }

    pub fn hosts_path(&self) -> PathBuf {
        self.hosts_path.clone().unwrap_or_else(default_hosts_path)
    }
}

pub fn resolve_config_path(explicit: Option<PathBuf>) -> PathBuf {
    if let Some(path) = explicit {
        return path;
    }
    if let Some(path) = env::var_os("GHAR_CONFIG") {
        return PathBuf::from(path);
    }

    let default = default_config_path();
    if default.exists() {
        return default;
    }

    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let portable = dir.join("ghar.toml");
        if portable.exists() {
            return portable;
        }
    }
    default
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal() -> Config {
        let mut config: Config =
            toml::from_str(r#"dns_servers = ["223.5.5.5", "tcp://1.1.1.1:53"]"#).unwrap();
        config.normalize_and_validate().unwrap();
        config
    }

    #[test]
    fn defaults_are_safe() {
        let config = minimal();
        assert_eq!(config.hostname, "github.com");
        assert_eq!(config.interval_secs, 60);
        assert_eq!(config.selected_ips, 2);
        assert_eq!(config.min_update_interval_secs, 300);
        assert_eq!(config.backup_count, 3);
        assert_eq!(config.ip_version, IpVersion::Dual);
        assert_eq!(config.ipv6_probe_host, "aliyun.com");
        assert_eq!(config.ipv6_probe_timeout_ms, 2000);
    }

    #[test]
    fn ipv6_probe_host_is_configurable() {
        let mut config = minimal();
        config.ipv6_probe_host = "2400:3200::1".into();
        assert!(config.normalize_and_validate().is_ok());
        config.ipv6_probe_host = "ipv6.example.com".into();
        assert!(config.normalize_and_validate().is_ok());
        config.ipv6_probe_host = "not a valid host".into();
        assert!(config.normalize_and_validate().is_err());
    }

    #[test]
    fn cleanup_settings_reject_typos_and_limit_backups() {
        assert!(CleanupSettings::parse("hosts_path = \"/tmp/hosts\"\n").is_ok());
        assert!(
            CleanupSettings::parse(
                "hostname = \"github.com\"\ndns_servers = [\"127.0.0.1\"]\nverbose = true\n"
            )
            .is_ok()
        );
        assert!(CleanupSettings::parse(include_str!("../packaging/ghar.toml.example")).is_ok());
        assert!(
            CleanupSettings::parse(include_str!("../packaging/windows/ghar.toml.example")).is_ok()
        );
        assert!(CleanupSettings::parse("hosts_pth = \"/tmp/hosts\"\n").is_err());
        assert!(CleanupSettings::parse("backup_count = 21\n").is_err());
        let missing = Path::new("/definitely/missing/ghar/config.toml");
        assert!(CleanupSettings::load(missing, false).is_err());
        assert!(CleanupSettings::load(missing, true).is_ok());
    }

    #[test]
    fn rejects_unknown_and_bad_values() {
        assert!(toml::from_str::<Config>(r#"dns_servers=["1.1.1.1"] unknown=1"#).is_err());
        let mut config = minimal();
        config.interval_secs = 1;
        assert!(config.normalize_and_validate().is_err());
        let mut config = minimal();
        config.dns_servers = vec!["not-an-ip".into()];
        assert!(config.normalize_and_validate().is_err());
    }
}
