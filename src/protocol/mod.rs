pub mod http;
pub mod socks5;

#[derive(Debug, Clone)]
pub enum AuthMethod {
    UserPass { username: String, password: String },
    IpAuth,
}

#[derive(Debug, Clone)]
pub struct ProxyRequest {
    pub target_host: String,
    pub target_port: u16,
    pub auth: AuthMethod,
    pub is_connect: bool,
}

impl ProxyRequest {
    pub fn target_addr(&self) -> String {
        format!("{}:{}", self.target_host, self.target_port)
    }
}

