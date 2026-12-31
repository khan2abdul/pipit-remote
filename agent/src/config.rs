use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Config {
    pub network: NetworkConfig,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct NetworkConfig {
    pub path: String,
    pub bind: String,
    pub port: u16,
    pub public_host: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            network: NetworkConfig::default(),
        }
    }
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            path: "tailscale".into(),
            bind: "127.0.0.1".into(),
            port: 8443,
            public_host: String::new(),
        }
    }
}

pub fn default_config_path() -> PathBuf {
    if let Some(path) = std::env::var_os("PIPIT_CONFIG") {
        return PathBuf::from(path);
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("pipit/config.toml");
    }
    std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join(".config/pipit/config.toml"))
        .unwrap_or_else(|| PathBuf::from("pipit-config.toml"))
}

impl Config {
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let path = match path {
            Some(path) => path.to_path_buf(),
            None => default_config_path(),
        };
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("read {}", path.display()))?;
        let config: Self =
            toml::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<()> {
        if !matches!(self.network.path.as_str(), "tailscale" | "public") {
            bail!("network.path must be \"tailscale\" or \"public\"");
        }
        Ok(())
    }

    pub fn bind_addr(&self) -> Result<SocketAddr> {
        format!("{}:{}", self.network.bind, self.network.port)
            .parse()
            .with_context(|| {
                format!(
                    "invalid bind address {}:{}",
                    self.network.bind, self.network.port
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_safe_local_bind() {
        let config = Config::default();
        assert_eq!(config.network.path, "tailscale");
        assert_eq!(config.network.bind, "127.0.0.1");
        assert_eq!(config.network.port, 8443);
        assert_eq!(
            config.bind_addr().unwrap().to_string(),
            "127.0.0.1:8443"
        );
    }

    #[test]
    fn parses_network_section() {
        let config: Config = toml::from_str(
            r#"
            [network]
            path = "public"
            bind = "0.0.0.0"
            port = 9443
            public_host = "example.duckdns.org"
            "#,
        )
        .unwrap();
        config.validate().unwrap();
        assert_eq!(config.network.path, "public");
        assert_eq!(config.bind_addr().unwrap().to_string(), "0.0.0.0:9443");
        assert_eq!(config.network.public_host, "example.duckdns.org");
    }

    #[test]
    fn rejects_unknown_network_path() {
        let config: Config = toml::from_str(
            r#"
            [network]
            path = "lan"
            "#,
        )
        .unwrap();
        assert!(config.validate().is_err());
    }
}
