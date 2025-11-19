use anyhow::Result;
use bytes::{BufMut, BytesMut};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tracing::debug;

use super::{AuthMethod, ProxyRequest};

const SOCKS5_VERSION: u8 = 0x05;
const NO_AUTH: u8 = 0x00;
const USERNAME_PASSWORD: u8 = 0x02;
const CMD_CONNECT: u8 = 0x01;
const CMD_UDP_ASSOCIATE: u8 = 0x03;
const ATYP_IPV4: u8 = 0x01;
const ATYP_DOMAIN: u8 = 0x03;
const ATYP_IPV6: u8 = 0x04;
const REP_SUCCESS: u8 = 0x00;
const REP_GENERAL_FAILURE: u8 = 0x01;

pub struct Socks5Handler;

impl Socks5Handler {
    /// Handle SOCKS5 handshake and return the target address
    pub async fn handle_handshake(stream: &mut TcpStream) -> Result<ProxyRequest> {
        // 1. Read client greeting
        let mut buf = [0u8; 257];
        stream.read_exact(&mut buf[0..2]).await?;

        let version = buf[0];
        let nmethods = buf[1] as usize;

        if version != SOCKS5_VERSION {
            anyhow::bail!("Invalid SOCKS5 version: {}", version);
        }

        // Read methods
        stream.read_exact(&mut buf[0..nmethods]).await?;
        let methods = &buf[0..nmethods];

        // Check for supported auth methods
        let has_no_auth = methods.contains(&NO_AUTH);
        let has_userpass = methods.contains(&USERNAME_PASSWORD);

        let (selected_method, auth) = if has_userpass {
            // Prefer username/password auth
            (USERNAME_PASSWORD, Self::handle_userpass_auth(stream).await?)
        } else if has_no_auth {
            // Fallback to no auth (IP-based)
            (NO_AUTH, AuthMethod::IpAuth)
        } else {
            anyhow::bail!("No supported authentication methods");
        };

        // Send method selection
        stream.write_all(&[SOCKS5_VERSION, selected_method]).await?;

        // 2. Read connection request
        stream.read_exact(&mut buf[0..4]).await?;

        if buf[0] != SOCKS5_VERSION {
            anyhow::bail!("Invalid SOCKS5 version in request");
        }

        let cmd = buf[1];
        let atyp = buf[3];

        if cmd != CMD_CONNECT && cmd != CMD_UDP_ASSOCIATE {
            Self::send_reply(stream, REP_GENERAL_FAILURE).await?;
            anyhow::bail!("Unsupported SOCKS5 command: {}", cmd);
        }

        // Parse target address
        let (target_host, target_port) = match atyp {
            ATYP_IPV4 => {
                stream.read_exact(&mut buf[0..4]).await?;
                let ip = Ipv4Addr::new(buf[0], buf[1], buf[2], buf[3]);
                stream.read_exact(&mut buf[0..2]).await?;
                let port = u16::from_be_bytes([buf[0], buf[1]]);
                (ip.to_string(), port)
            }
            ATYP_DOMAIN => {
                stream.read_exact(&mut buf[0..1]).await?;
                let len = buf[0] as usize;
                stream.read_exact(&mut buf[0..len]).await?;
                let domain = String::from_utf8_lossy(&buf[0..len]).to_string();
                stream.read_exact(&mut buf[0..2]).await?;
                let port = u16::from_be_bytes([buf[0], buf[1]]);
                (domain, port)
            }
            ATYP_IPV6 => {
                stream.read_exact(&mut buf[0..16]).await?;
                let ip = Ipv6Addr::from(<[u8; 16]>::try_from(&buf[0..16]).unwrap());
                stream.read_exact(&mut buf[0..2]).await?;
                let port = u16::from_be_bytes([buf[0], buf[1]]);
                (ip.to_string(), port)
            }
            _ => {
                Self::send_reply(stream, REP_GENERAL_FAILURE).await?;
                anyhow::bail!("Unsupported address type: {}", atyp);
            }
        };

        debug!(
            "SOCKS5 request: {}:{} (cmd: {})",
            target_host, target_port, cmd
        );

        Ok(ProxyRequest {
            target_host,
            target_port,
            auth,
            is_connect: cmd == CMD_CONNECT,
        })
    }

    async fn handle_userpass_auth(stream: &mut TcpStream) -> Result<AuthMethod> {
        let mut buf = [0u8; 513];

        // Read auth version
        stream.read_exact(&mut buf[0..1]).await?;
        if buf[0] != 0x01 {
            anyhow::bail!("Invalid username/password auth version");
        }

        // Read username
        stream.read_exact(&mut buf[0..1]).await?;
        let ulen = buf[0] as usize;
        stream.read_exact(&mut buf[0..ulen]).await?;
        let username = String::from_utf8_lossy(&buf[0..ulen]).to_string();

        // Read password
        stream.read_exact(&mut buf[0..1]).await?;
        let plen = buf[0] as usize;
        stream.read_exact(&mut buf[0..plen]).await?;
        let password = String::from_utf8_lossy(&buf[0..plen]).to_string();

        // Send success (actual auth validation happens later)
        stream.write_all(&[0x01, 0x00]).await?;

        Ok(AuthMethod::UserPass { username, password })
    }

    /// Send SOCKS5 success reply
    pub async fn send_success_reply(stream: &mut TcpStream, bind_addr: SocketAddr) -> Result<()> {
        let mut response = BytesMut::with_capacity(22);
        response.put_u8(SOCKS5_VERSION);
        response.put_u8(REP_SUCCESS);
        response.put_u8(0x00); // Reserved

        match bind_addr {
            SocketAddr::V4(addr) => {
                response.put_u8(ATYP_IPV4);
                response.put_slice(&addr.ip().octets());
                response.put_u16(addr.port());
            }
            SocketAddr::V6(addr) => {
                response.put_u8(ATYP_IPV6);
                response.put_slice(&addr.ip().octets());
                response.put_u16(addr.port());
            }
        }

        stream.write_all(&response).await?;
        Ok(())
    }

    async fn send_reply(stream: &mut TcpStream, reply: u8) -> Result<()> {
        let response = [
            SOCKS5_VERSION,
            reply,
            0x00,
            ATYP_IPV4,
            0,
            0,
            0,
            0,
            0,
            0,
        ];
        stream.write_all(&response).await?;
        Ok(())
    }
}

