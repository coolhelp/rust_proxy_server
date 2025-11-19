use crate::config::{Config, UpstreamProvider};
use anyhow::{Context, Result};
use dashmap::DashMap;
use rand::seq::SliceRandom;
use rand::Rng;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::debug;

#[derive(Debug, Clone)]
pub struct Credentials {
    pub user: String,
    pub password: String,
    pub package: String,
    pub country: String,
    pub state: String,
    pub city: String,
    pub session: String,
    pub time: String,
    pub pool: String,
    pub asn: String,
    pub isp: String,
    pub zip: String,
    pub speed: String,
    pub realm: String,
    pub r#type: String,
}

impl Default for Credentials {
    fn default() -> Self {
        Self {
            user: String::new(),
            password: String::new(),
            package: String::new(),
            country: String::new(),
            state: String::new(),
            city: String::new(),
            session: String::new(),
            time: String::new(),
            pool: "normal".to_string(),
            asn: String::new(),
            isp: String::new(),
            zip: String::new(),
            speed: String::new(),
            realm: String::new(),
            r#type: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct UpstreamProxy {
    pub addr: SocketAddr,
    pub username: String,
    pub password: String,
    pub is_socks5: bool,
    pub provider_name: String,
}

#[derive(Debug, Clone)]
struct CachedUpstream {
    proxy: UpstreamProxy,
    created_at: Instant,
    expires_at: Option<Instant>,
}

pub struct UpstreamSelector {
    providers: HashMap<String, Vec<Arc<UpstreamProvider>>>,
    cache: DashMap<String, CachedUpstream>,
    cache_ttl: Duration,
    sticky_max_ttl: Duration,
}

impl UpstreamSelector {
    pub fn new(config: &Config) -> Self {
        let mut providers: HashMap<String, Vec<Arc<UpstreamProvider>>> = HashMap::new();
        
        for provider in &config.upstream {
            providers
                .entry(provider.package.clone())
                .or_default()
                .push(Arc::new(provider.clone()));
        }
        
        Self {
            providers,
            cache: DashMap::new(),
            cache_ttl: Duration::from_secs(5 * 60), // 5 minutes
            sticky_max_ttl: Duration::from_secs(180 * 60), // 180 minutes
        }
    }

    /// Select upstream proxy based on credentials
    pub async fn select_upstream(&self, creds: &Credentials) -> Result<UpstreamProxy> {
        // Check for sticky session
        if !creds.session.is_empty() {
            if let Some(duration) = parse_time_duration(&creds.time) {
                let sticky_key = self.compute_sticky_key(creds);
                
                // Check cache
                if let Some(cached) = self.cache.get(&sticky_key) {
                    if let Some(expires_at) = cached.expires_at {
                        if Instant::now() < expires_at {
                            debug!("Using sticky session: {}", sticky_key);
                            return Ok(cached.proxy.clone());
                        }
                    }
                }

                // Create new sticky session
                let provider = self.select_provider(creds)?;
                let proxy = self.build_upstream_proxy(&provider, creds).await?;
                
                let capped_duration = duration.min(self.sticky_max_ttl);
                let cached = CachedUpstream {
                    proxy: proxy.clone(),
                    created_at: Instant::now(),
                    expires_at: Some(Instant::now() + capped_duration),
                };
                
                self.cache.insert(sticky_key, cached);
                return Ok(proxy);
            }
        }

        // Non-sticky flow with regular cache
        let cache_key = self.compute_cache_key(creds);
        
        if let Some(cached) = self.cache.get(&cache_key) {
            if cached.created_at.elapsed() < self.cache_ttl {
                debug!("Using cached upstream: {}", cache_key);
                return Ok(cached.proxy.clone());
            }
        }

        let provider = self.select_provider(creds)?;
        let proxy = self.build_upstream_proxy(&provider, creds).await?;
        
        let cached = CachedUpstream {
            proxy: proxy.clone(),
            created_at: Instant::now(),
            expires_at: None,
        };
        
        self.cache.insert(cache_key, cached);
        Ok(proxy)
    }

    fn select_provider(&self, creds: &Credentials) -> Result<Arc<UpstreamProvider>> {
        let unlocked_providers = vec!["iproyal", "netnut"];
        
        match creds.pool.as_str() {
            "unlocked" => {
                let name = unlocked_providers.choose(&mut rand::thread_rng())
                    .context("No unlocked providers available")?;
                self.get_provider_by_name(name)
            }
            "premium" => {
                self.get_provider_by_name("netnut")
            }
            _ => {
                // Normal pool: weighted random selection with country filter
                self.select_weighted_provider(&creds.package, &creds.country)
            }
        }
    }

    fn select_weighted_provider(&self, package: &str, country: &str) -> Result<Arc<UpstreamProvider>> {
        let providers = self.providers.get(package)
            .context(format!("No providers found for package: {}", package))?;

        if providers.is_empty() {
            anyhow::bail!("No providers available for package: {}", package);
        }

        // Filter by country if specified
        let filtered: Vec<_> = if !country.is_empty() {
            let country_upper = country.to_uppercase();
            providers
                .iter()
                .filter(|p| {
                    p.allowed_countries.is_empty()
                        || p.allowed_countries
                            .iter()
                            .any(|c| c.to_uppercase() == country_upper)
                })
                .collect()
        } else {
            providers.iter().collect()
        };

        if filtered.is_empty() {
            anyhow::bail!("No providers match country filter: {}", country);
        }

        // Weighted random selection
        let total_weight: u32 = filtered.iter().map(|p| p.weight).sum();
        if total_weight == 0 {
            anyhow::bail!("Total weight is zero");
        }

        let mut rng = rand::thread_rng();
        let mut random_weight = rng.gen_range(1..=total_weight);

        for provider in &filtered {
            if random_weight <= provider.weight {
                return Ok((*provider).clone());
            }
            random_weight -= provider.weight;
        }

        Ok(filtered[0].clone())
    }

    fn get_provider_by_name(&self, name: &str) -> Result<Arc<UpstreamProvider>> {
        for providers in self.providers.values() {
            for provider in providers {
                if provider.name == name {
                    return Ok(provider.clone());
                }
            }
        }
        anyhow::bail!("Provider not found: {}", name)
    }

    async fn build_upstream_proxy(
        &self,
        provider: &UpstreamProvider,
        creds: &Credentials,
    ) -> Result<UpstreamProxy> {
        // Select random IP from provider
        let ip_entry = provider.ips.choose(&mut rand::thread_rng())
            .context("No IPs configured for provider")?;

        let (host_port, is_socks5) = parse_upstream_url(ip_entry)?;
        
        // Parse host:port
        let parts: Vec<&str> = host_port.split(':').collect();
        if parts.len() != 2 {
            anyhow::bail!("Invalid upstream format: {}", host_port);
        }

        let host = parts[0];
        let port: u16 = parts[1].parse()
            .context(format!("Invalid port: {}", parts[1]))?;

        // Resolve hostname
        let ip_addr = tokio::net::lookup_host(format!("{}:{}", host, port))
            .await?
            .next()
            .context("Failed to resolve upstream host")?
            .ip();

        let addr = SocketAddr::new(ip_addr, port);

        // Build credentials based on provider config
        let (username, password) = self.build_credentials(provider, creds)?;

        Ok(UpstreamProxy {
            addr,
            username,
            password,
            is_socks5,
            provider_name: provider.name.clone(),
        })
    }

    fn build_credentials(
        &self,
        provider: &UpstreamProvider,
        creds: &Credentials,
    ) -> Result<(String, String)> {
        // Special handling for netnut/mobile
        if provider.name == "netnut" || provider.name == "mobile" {
            return Ok(self.build_netnut_credentials(provider, creds));
        }

        // Standard mapping-based credential building
        let separator = if provider.separator.is_empty() {
            "-"
        } else {
            &provider.separator
        };

        let cred_map = self.credentials_to_map(creds);
        
        let (username, password) = if provider.format_in == "password" {
            // Format in password
            let mut format = provider.password.clone();
            
            for (key, placeholder) in &provider.mapping {
                if let Some(value) = cred_map.get(key) {
                    if !value.is_empty() && value != "0" {
                        format.push_str(separator);
                        format.push_str(placeholder);
                        format.push_str(separator);
                        format.push_str(value);
                    }
                }
            }

            // Clean up double separators
            let format = format.replace(&format!("{}{}", separator, separator), separator);
            let format = format.trim_end_matches(separator).to_string();

            (provider.user.clone(), format)
        } else {
            // Format in username (default)
            let mut format = provider.user.clone();
            
            for (key, placeholder) in &provider.mapping {
                if let Some(value) = cred_map.get(key) {
                    if !value.is_empty() && value != "0" {
                        format.push_str(separator);
                        format.push_str(placeholder);
                        format.push_str(separator);
                        format.push_str(value);
                    }
                }
            }

            // Clean up double separators
            let format = format.replace(&format!("{}{}", separator, separator), separator);
            let format = format.trim_end_matches(separator).to_string();

            (format, provider.password.clone())
        };

        Ok((username, password))
    }

    fn build_netnut_credentials(
        &self,
        provider: &UpstreamProvider,
        creds: &Credentials,
    ) -> (String, String) {
        let mut username = provider.user.clone();
        
        if creds.package != "mobile" {
            let country = if creds.country.is_empty() {
                "any"
            } else {
                &creds.country
            };

            username = if !creds.city.is_empty() && !creds.state.is_empty() {
                format!("{}-res_sc-{}_{}_{}",
                    provider.user, country, creds.state, creds.city)
            } else if !creds.state.is_empty() {
                format!("{}-res_sc-{}_{}", provider.user, country, creds.state)
            } else {
                format!("{}-res-{}", provider.user, country)
            };
        }

        if !creds.session.is_empty() {
            let session_id = generate_netnut_session();
            username.push_str(&format!("-sid-{}", session_id));
        }

        (username, provider.password.clone())
    }

    fn credentials_to_map(&self, creds: &Credentials) -> HashMap<String, String> {
        let mut map = HashMap::new();
        map.insert("user".to_string(), creds.user.clone());
        map.insert("package".to_string(), creds.package.clone());
        map.insert("country".to_string(), creds.country.clone());
        map.insert("state".to_string(), creds.state.clone());
        map.insert("city".to_string(), creds.city.clone());
        map.insert("session".to_string(), creds.session.clone());
        map.insert("time".to_string(), creds.time.clone());
        map.insert("asn".to_string(), creds.asn.clone());
        map.insert("isp".to_string(), creds.isp.clone());
        map.insert("zip".to_string(), creds.zip.clone());
        map.insert("speed".to_string(), creds.speed.clone());
        map.insert("realm".to_string(), creds.realm.clone());
        map.insert("type".to_string(), creds.r#type.clone());
        map
    }

    fn compute_sticky_key(&self, creds: &Credentials) -> String {
        format!(
            "sticky:{}:{}:{}:{}",
            creds.user, creds.password, creds.package, creds.session
        )
    }

    fn compute_cache_key(&self, creds: &Credentials) -> String {
        format!(
            "cache:{}:{}:{}:{}:{}",
            creds.package, creds.country, creds.state, creds.city, creds.session
        )
    }

    /// Cleanup expired cache entries
    pub fn cleanup_cache(&self) {
        let now = Instant::now();
        self.cache.retain(|_, cached| {
            if let Some(expires_at) = cached.expires_at {
                now < expires_at
            } else {
                cached.created_at.elapsed() < self.cache_ttl
            }
        });
    }
}

fn parse_upstream_url(url: &str) -> Result<(String, bool)> {
    if let Some(stripped) = url.strip_prefix("socks5://") {
        Ok((stripped.to_string(), true))
    } else if let Some(stripped) = url.strip_prefix("http://") {
        Ok((stripped.to_string(), false))
    } else {
        Ok((url.to_string(), false))
    }
}

fn parse_time_duration(time_str: &str) -> Option<Duration> {
    let time_str = time_str.trim().to_lowercase();
    if time_str.is_empty() {
        return None;
    }

    let (num_str, multiplier) = if let Some(num) = time_str.strip_suffix('m') {
        (num, 60)
    } else if let Some(num) = time_str.strip_suffix('s') {
        (num, 1)
    } else {
        (&time_str[..], 1)
    };

    let seconds: i64 = num_str.parse().ok()?;
    if seconds <= 0 {
        return None;
    }

    let total_seconds = (seconds * multiplier).min(10800); // Cap at 180 minutes
    Some(Duration::from_secs(total_seconds as u64))
}

fn generate_netnut_session() -> String {
    let mut rng = rand::thread_rng();
    (0..8)
        .map(|_| rng.gen_range(0..10).to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_time_duration() {
        assert_eq!(parse_time_duration("60").unwrap(), Duration::from_secs(60));
        assert_eq!(parse_time_duration("60s").unwrap(), Duration::from_secs(60));
        assert_eq!(parse_time_duration("5m").unwrap(), Duration::from_secs(300));
        assert_eq!(parse_time_duration("200m").unwrap(), Duration::from_secs(10800)); // Capped
        assert!(parse_time_duration("0").is_none());
        assert!(parse_time_duration("-1").is_none());
    }

    #[test]
    fn test_parse_upstream_url() {
        let (host, is_socks) = parse_upstream_url("http://proxy.com:8080").unwrap();
        assert_eq!(host, "proxy.com:8080");
        assert!(!is_socks);

        let (host, is_socks) = parse_upstream_url("socks5://proxy.com:1080").unwrap();
        assert_eq!(host, "proxy.com:1080");
        assert!(is_socks);
    }
}

