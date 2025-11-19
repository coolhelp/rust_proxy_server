/// Simple proxy test client
/// 
/// Usage: cargo run --example test_proxy
/// 
/// This example:
/// 1. Connects to the local proxy
/// 2. Makes a simple HTTP request through the proxy
/// 3. Tests SOCKS5 connection
/// 4. Displays results

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("🧪 Riptide Proxy Test Client\n");

    // Test 1: HTTP CONNECT
    println!("Test 1: HTTP CONNECT to example.com:80");
    test_http_connect().await?;

    println!();

    // Test 2: SOCKS5 with auth
    println!("Test 2: SOCKS5 with authentication");
    test_socks5().await?;

    println!("\n✅ All tests completed!");

    Ok(())
}

async fn test_http_connect() -> Result<(), Box<dyn std::error::Error>> {
    let proxy_addr = "127.0.0.1:8080";
    
    // Connect to proxy
    let mut stream = TcpStream::connect(proxy_addr).await?;
    println!("  ✓ Connected to proxy: {}", proxy_addr);

    // Send CONNECT request with authentication
    let username = "testuser";
    let password = "testpass";
    use base64::Engine;
    let auth = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", username, password));

    let request = format!(
        "CONNECT example.com:80 HTTP/1.1\r\n\
         Host: example.com:80\r\n\
         Proxy-Authorization: Basic {}\r\n\
         \r\n",
        auth
    );

    stream.write_all(request.as_bytes()).await?;
    println!("  ✓ Sent CONNECT request");

    // Read response
    let mut buf = vec![0u8; 1024];
    let n = stream.read(&mut buf).await?;
    let response = String::from_utf8_lossy(&buf[..n]);

    if response.contains("200") {
        println!("  ✓ Tunnel established: 200 OK");
    } else {
        println!("  ✗ Tunnel failed: {}", response.lines().next().unwrap_or(""));
        return Ok(());
    }

    // Send HTTP request through tunnel
    let http_request = "GET / HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n";
    stream.write_all(http_request.as_bytes()).await?;
    println!("  ✓ Sent HTTP GET request");

    // Read response (first few bytes)
    let n = stream.read(&mut buf).await?;
    let response = String::from_utf8_lossy(&buf[..n.min(200)]);
    println!("  ✓ Received response: {} bytes", n);
    println!("  Response preview: {}", response.lines().next().unwrap_or(""));

    Ok(())
}

async fn test_socks5() -> Result<(), Box<dyn std::error::Error>> {
    let proxy_addr = "127.0.0.1:8080";
    
    // Connect to proxy
    let mut stream = TcpStream::connect(proxy_addr).await?;
    println!("  ✓ Connected to proxy: {}", proxy_addr);

    // SOCKS5 greeting with username/password auth
    stream.write_all(&[0x05, 0x01, 0x02]).await?;
    println!("  ✓ Sent SOCKS5 greeting");

    // Read method selection
    let mut buf = [0u8; 2];
    stream.read_exact(&mut buf).await?;
    
    if buf[0] != 0x05 {
        println!("  ✗ Invalid SOCKS5 version: {}", buf[0]);
        return Ok(());
    }

    if buf[1] == 0x02 {
        println!("  ✓ Server selected username/password auth");

        // Send credentials
        let username = "testuser";
        let password = "testpass";
        
        let mut auth_buf = Vec::new();
        auth_buf.push(0x01); // Auth version
        auth_buf.push(username.len() as u8);
        auth_buf.extend_from_slice(username.as_bytes());
        auth_buf.push(password.len() as u8);
        auth_buf.extend_from_slice(password.as_bytes());
        
        stream.write_all(&auth_buf).await?;
        println!("  ✓ Sent authentication");

        // Read auth response
        stream.read_exact(&mut buf).await?;
        if buf[1] == 0x00 {
            println!("  ✓ Authentication successful");
        } else {
            println!("  ✗ Authentication failed");
            return Ok(());
        }
    }

    // Send CONNECT request
    let target_host = "example.com";
    let target_port = 80u16;
    
    let mut connect_buf = Vec::new();
    connect_buf.extend_from_slice(&[0x05, 0x01, 0x00, 0x03]); // VER, CMD, RSV, ATYP=domain
    connect_buf.push(target_host.len() as u8);
    connect_buf.extend_from_slice(target_host.as_bytes());
    connect_buf.extend_from_slice(&target_port.to_be_bytes());
    
    stream.write_all(&connect_buf).await?;
    println!("  ✓ Sent CONNECT to {}:{}", target_host, target_port);

    // Read CONNECT response
    stream.read_exact(&mut buf).await?;
    
    if buf[1] == 0x00 {
        println!("  ✓ SOCKS5 tunnel established");
        
        // Skip bind address
        let mut atyp_buf = [0u8; 2];
        stream.read_exact(&mut atyp_buf).await?;
        match atyp_buf[1] {
            0x01 => { stream.read_exact(&mut [0u8; 6]).await?; } // IPv4 + port
            0x03 => {
                let mut len_buf = [0u8; 1];
                stream.read_exact(&mut len_buf).await?;
                let len = len_buf[0] as usize;
                stream.read_exact(&mut vec![0u8; len + 2]).await?; // Domain + port
            }
            0x04 => { stream.read_exact(&mut [0u8; 18]).await?; } // IPv6 + port
            _ => {}
        }

        // Send HTTP request through SOCKS5 tunnel
        let http_request = "GET / HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n";
        stream.write_all(http_request.as_bytes()).await?;
        println!("  ✓ Sent HTTP request through tunnel");

        // Read response
        let mut buf = vec![0u8; 1024];
        let n = stream.read(&mut buf).await?;
        println!("  ✓ Received response: {} bytes", n);
    } else {
        println!("  ✗ SOCKS5 connect failed: {}", buf[1]);
    }

    Ok(())
}

