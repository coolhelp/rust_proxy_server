use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::net::IpAddr;
use anyhow::{Context, Result};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Config {
    pub server: ServerConfig,
    pub api: Vec<ApiConfig>,
    pub upstream: Vec<UpstreamProvider>,
    #[serde(default)]
    pub subnets: Vec<String>,
    #[serde(default)]
    pub ipv6: Vec<String>,
    #[serde(default)]
    pub clickhouse: Option<ClickhouseConfig>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ServerConfig {
    pub logging: String,
    #[serde(rename = "sni-check")]
    pub sni_check: bool,
    pub inflation: i32,
    #[serde(rename = "update-interval")]
    pub update_interval: u64,
    #[serde(rename = "node-name")]
    pub node_name: String,
    #[serde(rename = "source-ips", default)]
    pub source_ips: Vec<String>,
    pub retries: RetryConfig,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RetryConfig {
    #[serde(rename = "max-retries")]
    pub max_retries: u32,
    pub timeout: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ApiConfig {
    pub name: String,
    #[serde(rename = "base-url")]
    pub base_url: String,
    #[serde(rename = "api-key")]
    pub api_key: String,
    #[serde(rename = "default-package")]
    pub default_package: String,
    pub legacy: bool,
    pub ports: ServerPorts,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ServerPorts {
    pub userpass: String,
    pub ipauth: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ClickhouseConfig {
    pub host: String,
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct UpstreamProvider {
    pub name: String,
    pub ips: Vec<String>,
    pub user: String,
    pub password: String,
    pub weight: u32,
    #[serde(rename = "format-in")]
    pub format_in: String,
    pub package: String,
    pub mapping: HashMap<String, String>,
    pub separator: String,
    #[serde(rename = "allowed-countries", default)]
    pub allowed_countries: Vec<String>,
}

impl Config {
    pub fn from_file(path: &str) -> Result<Self> {
        let contents = fs::read_to_string(path)
            .context(format!("Failed to read config file: {}", path))?;
        
        let config: Config = serde_json::from_str(&contents)
            .context("Failed to parse config JSON")?;
        
        Ok(config)
    }

    /// Parse port range from string like "8080-8080" or "8080-8090"
    pub fn parse_port_range(range: &str) -> Result<Vec<u16>> {
        let parts: Vec<&str> = range.split('-').collect();
        if parts.len() != 2 {
            anyhow::bail!("Invalid port range format: {}", range);
        }
        
        let start: u16 = parts[0].parse()
            .context(format!("Invalid start port: {}", parts[0]))?;
        let end: u16 = parts[1].parse()
            .context(format!("Invalid end port: {}", parts[1]))?;
        
        if start > end {
            anyhow::bail!("Start port {} is greater than end port {}", start, end);
        }
        
        Ok((start..=end).collect())
    }

    /// Get all userpass ports from all API configs
    pub fn get_userpass_ports(&self) -> Result<Vec<u16>> {
        let mut ports = Vec::new();
        for api in &self.api {
            let range_ports = Self::parse_port_range(&api.ports.userpass)?;
            ports.extend(range_ports);
        }
        Ok(ports)
    }

    /// Parse source IPs
    pub fn get_source_ips(&self) -> Vec<IpAddr> {
        self.server.source_ips
            .iter()
            .filter_map(|s| s.parse().ok())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_port_range() {
        assert_eq!(Config::parse_port_range("8080-8080").unwrap(), vec![8080]);
        assert_eq!(Config::parse_port_range("8080-8082").unwrap(), vec![8080, 8081, 8082]);
    }
}

