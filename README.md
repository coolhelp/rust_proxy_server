# Riptide Proxy Server - Rust Implementation (Phase 1 MVP)

High-performance proxy server written in Rust with io_uring support for zero-copy data transfer.

## Features (Phase 1)

✅ **Upstream Connections**
- HTTP and SOCKS5 upstream proxy support
- Parameter mapping (country, state, city, session, time, etc.)
- Weighted provider selection
- Sticky sessions with TTL
- DNS caching

✅ **User Limits**
- **Thread Limit**: Concurrent connection limits per user
- **Speed Limit**: Throughput throttling (Mbps → MB/s with token bucket)
- **Bandwidth Limit**: Total data quota tracking (GB)

✅ **Protocol Support**
- HTTP CONNECT proxy
- SOCKS5 with username/password authentication
- IP-based authentication fallback

✅ **Performance**
- io_uring zero-copy data path (Linux)
- Buffered copy fallback for compatibility
- Statistics and metrics tracking
- Async/await with Tokio runtime

## Architecture

```
┌─────────────┐
│   Client    │
└──────┬──────┘
       │ SOCKS5/HTTP
       ▼
┌─────────────────────┐
│  Protocol Handler   │
│  - HTTP CONNECT     │
│  - SOCKS5           │
└──────┬──────────────┘
       │
       ▼
┌─────────────────────┐
│   Auth & Limits     │
│  - Thread cap       │
│  - Speed limiter    │
│  - Bandwidth quota  │
└──────┬──────────────┘
       │
       ▼
┌─────────────────────┐
│ Upstream Selector   │
│  - Provider pools   │
│  - Parameter map    │
│  - Sticky sessions  │
└──────┬──────────────┘
       │
       ▼
┌─────────────────────┐
│   Data Tunnel       │
│  - io_uring (Linux) │
│  - Buffered copy    │
└──────┬──────────────┘
       │
       ▼
┌─────────────┐
│  Upstream   │
│   Proxy     │
└─────────────┘
```

## Building

### Prerequisites

- Rust 1.70+ (install from https://rustup.rs/)
- Linux kernel 5.1+ (for io_uring support)

### Build

```bash
cd rust

# Debug build
cargo build

# Release build (optimized)
cargo build --release

# With io_uring support (Linux only)
cargo build --release --features io_uring
```

### Build Output

```
target/release/riptide     # Main proxy binary
```

## Running

### Start the Proxy

```bash
# Use default config path
cargo run --release

# Or specify config file
cargo run --release -- ../cmd/riptide/config.json

# With io_uring
cargo run --release --features io_uring -- ../cmd/riptide/config.json
```

### Configuration

The proxy uses the same `config.json` format as the Go version:

```json
{
  "server": {
    "logging": "info",
    "node-name": "test-node",
    "update-interval": 10,
    "source-ips": ["1.2.3.4"]
  },
  "api": [{
    "name": "main",
    "base-url": "http://api.example.com",
    "api-key": "your-key",
    "ports": {
      "userpass": "8080-8080"
    }
  }],
  "upstream": [{
    "name": "residential",
    "ips": ["http://upstream.proxy.com:10000"],
    "user": "username",
    "password": "password",
    "mapping": {
      "country": "country",
      "session": "session"
    },
    "separator": "-",
    "format-in": "username",
    "weight": 100,
    "package": "residential"
  }]
}
```

## Testing

### 1. Basic Proxy Test

```bash
cargo run --example test_proxy
```

Tests:
- HTTP CONNECT with authentication
- SOCKS5 with username/password auth
- Actual HTTP requests through tunnel

### 2. Load Testing

```bash
# Default: 100 connections for 60 seconds
cargo run --example load_test

# Custom parameters (modify source code)
# - connections: number of concurrent connections
# - duration: test duration in seconds
```

Tests:
- CPU usage under load
- RAM usage with many connections
- Connection success rate
- Throughput metrics

### 3. Manual Testing with curl

**HTTP CONNECT:**
```bash
curl -x http://testuser:testpass@127.0.0.1:8080 http://example.com
```

**With parameters:**
```bash
curl -x http://testuser-country-US-session-abc123-time-5m:testpass@127.0.0.1:8080 http://example.com
```

### 4. Testing with proxychains (SOCKS5)

Edit `/etc/proxychains.conf`:
```
[ProxyList]
socks5 127.0.0.1 8080 testuser testpass
```

Then:
```bash
proxychains curl http://example.com
```

## Username Parameter Mapping

The proxy supports credential tagging via the username field:

```
base_username-country-US-state-CA-city-LA-session-abc123-time-5m
```

**Supported Parameters:**
- `country`: ISO country code (e.g., US, GB, DE)
- `state`: State/region code
- `city`: City name
- `session`: Session ID for sticky sessions
- `time`: Session TTL (e.g., 5m, 60s, 120m - capped at 180m)
- `pool`: Provider pool selection (normal, unlocked, premium)
- `asn`, `isp`, `zip`, `speed`: Additional routing parameters

## Limits Configuration

Set limits programmatically (see `src/main.rs`):

```rust
let limits = LimitsManager::new();

// Thread limit: max concurrent connections
limits.set_thread_limit(key, 10);

// Speed limit: throughput in Mbps
limits.set_speed_limit(key, 50.0);

// Bandwidth limit: total quota in bytes
limits.set_bandwidth_limit(key, 10 * 1024 * 1024 * 1024); // 10 GB
```

## Monitoring

### Statistics Output

The proxy logs statistics every 30 seconds:

```
📈 Tunnel Statistics:
  io_uring bytes: 1234567890 (92.3%)
  copy path bytes: 98765432
  io_uring tunnels: 5432
  copy path tunnels: 123
  io_uring fallbacks: 5
```

### Metrics

- **io_uring percentage**: Shows % of data transferred via zero-copy path
- **Fallback count**: Number of times io_uring failed and fell back to copy
- **Per-tunnel bytes**: Upstream/downstream byte counts

## Performance Tuning

### System Limits

```bash
# Increase file descriptors
ulimit -n 1000000

# For io_uring
echo 0 > /proc/sys/kernel/io_uring_disabled
```

### Rust Optimizations

The release build includes:
- LTO (Link-Time Optimization)
- Codegen units = 1 for maximum optimization
- Strip symbols for smaller binary

## Phase 1 Scope

✅ **Implemented:**
1. Upstream connection with parameter mapping
2. User limits (thread/speed/bandwidth)
3. SOCKS5 and HTTP CONNECT handlers
4. Buffered tunnel with throttling
5. io_uring framework (Linux)
6. Test utilities

⏳ **Future Phases:**
- Control plane sync (`/riptide`, `/blacklists` APIs)
- Reporter (`/riptide/report` endpoint)
- Full io_uring splice implementation
- ACL blacklists and whitelists
- ClickHouse integration
- Node-level overload protection

## Troubleshooting

### Connection Refused
- Check if proxy is running: `netstat -tlnp | grep 8080`
- Verify config ports match connection attempts

### Authentication Failed
- Ensure username/password format is correct
- Check limits aren't exceeded (thread cap)

### io_uring Not Working
- Verify Linux kernel 5.1+: `uname -r`
- Check io_uring enabled: `cat /proc/sys/kernel/io_uring_disabled`
- Build with feature: `--features io_uring`

### High Memory Usage
- Normal: ~32 KB per connection (buffer pool)
- Check for connection leaks in logs
- Reduce concurrent connections or increase RAM

## License

Same as parent project.

## Contact

Phase 1 MVP delivered for testing and validation.

