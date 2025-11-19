use crate::config::Config;
use crate::limits::LimitsManager;
use crate::protocol::http::HttpHandler;
use crate::protocol::socks5::Socks5Handler;
use crate::protocol::{AuthMethod, ProxyRequest};
use crate::tunnel;
use crate::upstream::{Credentials, UpstreamProxy, UpstreamSelector};
use anyhow::{Context, Result};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{timeout, Duration};
use tracing::{debug, error, info, warn};

pub struct ProxyServer {
    config: Arc<Config>,
    limits: Arc<LimitsManager>,
    upstream_selector: Arc<UpstreamSelector>,
}

impl ProxyServer {
    pub fn new(config: Config) -> Self {
        let upstream_selector = UpstreamSelector::new(&config);

        Self {
            config: Arc::new(config),
            limits: Arc::new(LimitsManager::new()),
            upstream_selector: Arc::new(upstream_selector),
        }
    }

    pub fn limits(&self) -> Arc<LimitsManager> {
        self.limits.clone()
    }

    /// Start listening on all configured ports
    pub async fn start(&self) -> Result<()> {
        let ports = self.config.get_userpass_ports()?;

        info!("Starting proxy server on {} ports", ports.len());

        let mut tasks = Vec::new();

        for port in ports {
            let addr = SocketAddr::from(([0, 0, 0, 0], port));
            let listener = TcpListener::bind(addr)
                .await
                .context(format!("Failed to bind to {}", addr))?;

            info!("Listening on {}", addr);

            let server = self.clone();
            let task = tokio::spawn(async move {
                if let Err(e) = server.accept_loop(listener).await {
                    error!("Accept loop error on {}: {}", addr, e);
                }
            });

            tasks.push(task);
        }

        // Wait for all listeners
        for task in tasks {
            let _ = task.await;
        }

        Ok(())
    }

    async fn accept_loop(&self, listener: TcpListener) -> Result<()> {
        loop {
            let (stream, client_addr) = listener.accept().await?;
            debug!("Accepted connection from {}", client_addr);

            let server = self.clone();
            tokio::spawn(async move {
                if let Err(e) = server.handle_connection(stream, client_addr).await {
                    warn!("Connection error from {}: {}", client_addr, e);
                }
            });
        }
    }

    async fn handle_connection(&self, mut stream: TcpStream, client_addr: SocketAddr) -> Result<()> {
        // Set TCP options
        stream.set_nodelay(true)?;

        // Detect protocol by peeking first byte
        let mut peek_buf = [0u8; 1];
        stream.peek(&mut peek_buf).await?;

        let is_socks5 = peek_buf[0] == 0x05;

        // Parse request
        let request = if is_socks5 {
            Socks5Handler::handle_handshake(&mut stream).await?
        } else {
            HttpHandler::handle_request(&mut stream).await?
        };

        debug!(
            "Request from {}: {} -> {}:{}",
            client_addr, 
            match &request.auth {
                AuthMethod::UserPass { username, .. } => username.as_str(),
                AuthMethod::IpAuth => "IP-Auth",
            },
            request.target_host,
            request.target_port
        );

        // Parse credentials from auth
        let (key, credentials) = self.parse_credentials(&request.auth, client_addr)?;

        // Check limits (will be Some if no limit set, or None if limit exceeded)
        let thread_guard = self.limits
            .try_acquire_thread(&key)
            .context("Thread limit exceeded")?;

        if self.limits.is_bandwidth_exhausted(&key) {
            anyhow::bail!("Bandwidth quota exhausted");
        }

        // Select upstream
        let upstream_proxy = self.upstream_selector
            .select_upstream(&credentials)
            .await?;

        debug!(
            "Selected upstream: {} ({})",
            upstream_proxy.provider_name, upstream_proxy.addr
        );

        // Connect to upstream
        let upstream_stream = self.connect_upstream(&upstream_proxy, &request).await?;

        // Send success response to client
        if is_socks5 {
            Socks5Handler::send_success_reply(&mut stream, upstream_stream.local_addr()?).await?;
        } else if request.is_connect {
            HttpHandler::send_connect_response(&mut stream).await?;
        }

        // Get speed limiter
        let speed_limiter = self.limits.get_speed_limiter(&key);

        // Tunnel data
        let (bytes_up, bytes_down) = tunnel::tunnel_data(
            stream,
            upstream_stream,
            speed_limiter,
            key.clone(),
        )
        .await?;

        // Track bandwidth
        let total_bytes = bytes_up + bytes_down;
        self.limits.add_bandwidth(&key, total_bytes as i64);

        debug!(
            "Connection closed: {} (up: {}, down: {}, total: {})",
            client_addr, bytes_up, bytes_down, total_bytes
        );

        drop(thread_guard); // Release thread slot

        Ok(())
    }

    async fn connect_upstream(
        &self,
        upstream: &UpstreamProxy,
        request: &ProxyRequest,
    ) -> Result<TcpStream> {
        let connect_timeout = Duration::from_secs(20);

        let mut stream = timeout(connect_timeout, TcpStream::connect(upstream.addr))
            .await
            .context("Upstream connection timeout")??;

        stream.set_nodelay(true)?;

        if upstream.is_socks5 {
            // Connect via SOCKS5
            self.socks5_connect(&mut stream, upstream, request).await?;
        } else {
            // Connect via HTTP CONNECT
            self.http_connect(&mut stream, upstream, request).await?;
        }

        Ok(stream)
    }

    async fn socks5_connect(
        &self,
        stream: &mut TcpStream,
        upstream: &UpstreamProxy,
        request: &ProxyRequest,
    ) -> Result<()> {
        // Send SOCKS5 greeting with auth
        stream.write_all(&[0x05, 0x01, 0x02]).await?;

        // Read method selection
        let mut buf = [0u8; 2];
        stream.read_exact(&mut buf).await?;

        if buf[1] == 0x02 {
            // Username/password auth
            let mut auth_buf = Vec::new();
            auth_buf.push(0x01); // Auth version
            auth_buf.push(upstream.username.len() as u8);
            auth_buf.extend_from_slice(upstream.username.as_bytes());
            auth_buf.push(upstream.password.len() as u8);
            auth_buf.extend_from_slice(upstream.password.as_bytes());
            stream.write_all(&auth_buf).await?;

            // Read auth response
            stream.read_exact(&mut buf).await?;
            if buf[1] != 0x00 {
                anyhow::bail!("SOCKS5 auth failed");
            }
        }

        // Send CONNECT request
        let mut connect_buf = Vec::new();
        connect_buf.extend_from_slice(&[0x05, 0x01, 0x00, 0x03]); // VER, CMD, RSV, ATYP=domain
        connect_buf.push(request.target_host.len() as u8);
        connect_buf.extend_from_slice(request.target_host.as_bytes());
        connect_buf.extend_from_slice(&request.target_port.to_be_bytes());
        stream.write_all(&connect_buf).await?;

        // Read CONNECT response
        stream.read_exact(&mut buf[..]).await?;
        if buf[1] != 0x00 {
            anyhow::bail!("SOCKS5 connect failed: {}", buf[1]);
        }

        // Skip bind address
        stream.read_exact(&mut buf[..2]).await?;
        let atyp = buf[1];
        match atyp {
            0x01 => { stream.read_exact(&mut [0u8; 6]).await?; }, // IPv4 + port
            0x03 => {
                let mut len_buf = [0u8; 1];
                stream.read_exact(&mut len_buf).await?;
                let len = len_buf[0] as usize;
                let mut domain_buf = vec![0u8; len + 2];
                stream.read_exact(&mut domain_buf).await?; // Domain + port
            }
            0x04 => { stream.read_exact(&mut [0u8; 18]).await?; }, // IPv6 + port
            _ => anyhow::bail!("Unknown address type: {}", atyp),
        }

        Ok(())
    }

    async fn http_connect(
        &self,
        stream: &mut TcpStream,
        upstream: &UpstreamProxy,
        request: &ProxyRequest,
    ) -> Result<()> {
        // Send HTTP CONNECT request
        let auth = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            format!("{}:{}", upstream.username, upstream.password),
        );

        let connect_req = format!(
            "CONNECT {}:{} HTTP/1.1\r\n\
             Host: {}:{}\r\n\
             Proxy-Authorization: Basic {}\r\n\
             \r\n",
            request.target_host,
            request.target_port,
            request.target_host,
            request.target_port,
            auth
        );

        stream.write_all(connect_req.as_bytes()).await?;

        // Read response
        let mut buf = vec![0u8; 1024];
        let n = stream.read(&mut buf).await?;
        let response = String::from_utf8_lossy(&buf[..n]);

        if !response.contains("200") {
            anyhow::bail!("HTTP CONNECT failed: {}", response.lines().next().unwrap_or(""));
        }

        Ok(())
    }

    fn parse_credentials(
        &self,
        auth: &AuthMethod,
        client_addr: SocketAddr,
    ) -> Result<(String, Credentials)> {
        match auth {
            AuthMethod::UserPass { username, password } => {
                let credentials = Self::parse_username_credentials(username, password)?;
                let key = format!(
                    "userpass:{}:{}:{}:{}",
                    credentials.user, password, credentials.package, credentials.r#type
                );
                Ok((key, credentials))
            }
            AuthMethod::IpAuth => {
                // IP-based auth: use client IP as key
                let key = format!("ipauth:{}", client_addr.ip());
                let credentials = Credentials::default();
                Ok((key, credentials))
            }
        }
    }

    fn parse_username_credentials(username: &str, password: &str) -> Result<Credentials> {
        // Parse username format: user-country-US-state-CA-city-LA-session-abc123-time-60m
        let mut creds = Credentials {
            user: username.to_string(),
            password: password.to_string(),
            ..Default::default()
        };

        let parts: Vec<&str> = username.split('-').collect();
        
        // First part is always the base username
        if !parts.is_empty() {
            creds.user = parts[0].to_string();
        }

        // Parse key-value pairs
        let mut i = 1;
        while i < parts.len() {
            if i + 1 < parts.len() {
                let key = parts[i];
                let value = parts[i + 1];

                match key {
                    "country" => creds.country = value.to_string(),
                    "state" => creds.state = value.to_string(),
                    "city" => creds.city = value.to_string(),
                    "session" => creds.session = value.to_string(),
                    "time" => creds.time = value.to_string(),
                    "pool" => creds.pool = value.to_string(),
                    "asn" => creds.asn = value.to_string(),
                    "isp" => creds.isp = value.to_string(),
                    "zip" => creds.zip = value.to_string(),
                    "speed" => creds.speed = value.to_string(),
                    "realm" => creds.realm = value.to_string(),
                    "type" => creds.r#type = value.to_string(),
                    "package" => creds.package = value.to_string(),
                    _ => {}
                }

                i += 2;
            } else {
                i += 1;
            }
        }

        // Default package from config if not specified
        if creds.package.is_empty() {
            creds.package = "residential".to_string();
        }

        Ok(creds)
    }
}

impl Clone for ProxyServer {
    fn clone(&self) -> Self {
        Self {
            config: self.config.clone(),
            limits: self.limits.clone(),
            upstream_selector: self.upstream_selector.clone(),
        }
    }
}

