use anyhow::{Context, Result};
use base64::Engine;
use httparse::{Request, EMPTY_HEADER};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tracing::debug;

use super::{AuthMethod, ProxyRequest};

const MAX_HEADERS: usize = 64;

pub struct HttpHandler;

impl HttpHandler {
    /// Parse HTTP CONNECT or HTTP proxy request
    pub async fn handle_request(stream: &mut TcpStream) -> Result<ProxyRequest> {
        let mut buf = vec![0u8; 8192];
        let mut total_read = 0;

        // Read HTTP request headers
        loop {
            let n = stream.read(&mut buf[total_read..]).await?;
            if n == 0 {
                anyhow::bail!("Connection closed while reading HTTP request");
            }
            total_read += n;

            let mut headers = [EMPTY_HEADER; MAX_HEADERS];
            let mut req = Request::new(&mut headers);

            match req.parse(&buf[..total_read])? {
                httparse::Status::Complete(header_len) => {
                    return Self::parse_request(req, header_len, &buf[..total_read]);
                }
                httparse::Status::Partial => {
                    if total_read >= buf.len() {
                        anyhow::bail!("HTTP request headers too large");
                    }
                    continue;
                }
            }
        }
    }

    fn parse_request(
        req: Request,
        _header_len: usize,
        _buf: &[u8],
    ) -> Result<ProxyRequest> {
        let method = req.method.context("Missing HTTP method")?;
        let path = req.path.context("Missing HTTP path")?;

        debug!("HTTP request: {} {}", method, path);

        // Extract Proxy-Authorization header
        let auth = Self::extract_auth(&req)?;

        // Parse target
        let (target_host, target_port, is_connect) = if method == "CONNECT" {
            // CONNECT method: path is "host:port"
            Self::parse_connect_target(path)?
        } else {
            // HTTP proxy: path is full URL or host
            Self::parse_http_target(path)?
        };

        Ok(ProxyRequest {
            target_host,
            target_port,
            auth,
            is_connect,
        })
    }

    fn extract_auth(req: &Request) -> Result<AuthMethod> {
        for header in req.headers.iter() {
            if header.name.eq_ignore_ascii_case("Proxy-Authorization") {
                let value = std::str::from_utf8(header.value)?;
                return Self::parse_proxy_auth(value);
            }
        }

        // No auth header means IP-based auth
        Ok(AuthMethod::IpAuth)
    }

    fn parse_proxy_auth(value: &str) -> Result<AuthMethod> {
        if let Some(encoded) = value.strip_prefix("Basic ") {
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .context("Failed to decode base64 auth")?;
            let auth_str = String::from_utf8(decoded)?;

            if let Some((username, password)) = auth_str.split_once(':') {
                return Ok(AuthMethod::UserPass {
                    username: username.to_string(),
                    password: password.to_string(),
                });
            }
        }

        anyhow::bail!("Invalid Proxy-Authorization format")
    }

    fn parse_connect_target(path: &str) -> Result<(String, u16, bool)> {
        if let Some((host, port_str)) = path.rsplit_once(':') {
            let port = port_str
                .parse()
                .context(format!("Invalid port in CONNECT: {}", port_str))?;
            Ok((host.to_string(), port, true))
        } else {
            anyhow::bail!("Invalid CONNECT target: {}", path);
        }
    }

    fn parse_http_target(path: &str) -> Result<(String, u16, bool)> {
        // Try to parse as URL
        if path.starts_with("http://") {
            let without_scheme = &path[7..];
            if let Some((host_port, _path)) = without_scheme.split_once('/') {
                return Self::parse_host_port(host_port, 80);
            } else {
                return Self::parse_host_port(without_scheme, 80);
            }
        }

        // Fallback: assume it's just host:port or host
        Self::parse_host_port(path, 80)
    }

    fn parse_host_port(host_port: &str, default_port: u16) -> Result<(String, u16, bool)> {
        if let Some((host, port_str)) = host_port.rsplit_once(':') {
            let port = port_str
                .parse()
                .unwrap_or(default_port);
            Ok((host.to_string(), port, false))
        } else {
            Ok((host_port.to_string(), default_port, false))
        }
    }

    /// Send HTTP 200 Connection Established response
    pub async fn send_connect_response(stream: &mut TcpStream) -> Result<()> {
        let response = b"HTTP/1.1 200 Connection Established\r\n\r\n";
        stream.write_all(response).await?;
        Ok(())
    }

    /// Send HTTP error response
    pub async fn send_error_response(stream: &mut TcpStream, code: u16, message: &str) -> Result<()> {
        let response = format!(
            "HTTP/1.1 {} {}\r\nContent-Length: 0\r\n\r\n",
            code, message
        );
        stream.write_all(response.as_bytes()).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_connect_target() {
        let (host, port, is_connect) = HttpHandler::parse_connect_target("example.com:443").unwrap();
        assert_eq!(host, "example.com");
        assert_eq!(port, 443);
        assert!(is_connect);
    }

    #[test]
    fn test_parse_http_target() {
        let (host, port, is_connect) = HttpHandler::parse_http_target("http://example.com:8080/path").unwrap();
        assert_eq!(host, "example.com");
        assert_eq!(port, 8080);
        assert!(!is_connect);
    }
}

