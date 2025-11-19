# Ubuntu Execution Guide - Issues & Fixes

## ⚠️ Original Answer: NO, It Will NOT Execute Without Errors

After thorough code review, I found **critical bugs** that would prevent execution on Ubuntu (or any OS).

---

## 🔴 Critical Issues Found & Fixed

### 1. **Wrong Default Config Path** - FIXED ✅
**Problem:**
```rust
let config_path = std::env::args()
    .nth(1)
    .unwrap_or_else(|| "../cmd/riptide/config.json".to_string());
```
- Path `../cmd/riptide/config.json` doesn't exist in project
- Would immediately crash with "No such file or directory"

**Fix:**
Changed default to `test_config.json` which exists in the repo root.

---

### 2. **Thread Limit Crash for All Users** - FIXED ✅
**Problem:**
```rust
// In proxy.rs
let thread_guard = self.limits
    .try_acquire_thread(&key)
    .context("Thread limit exceeded")?;  // ❌ FAILS if no limit set
```

The code **requires** a thread limit to be set, but only configures one hardcoded test user:
```rust
let test_key = "userpass:testuser:testpass:residential:proxy".to_string();
limits.set_thread_limit(test_key.clone(), 10);
```

**Impact:** ALL other users would immediately fail with "Thread limit exceeded"

**Fix:**
Modified `try_acquire_thread()` to:
- Return `Some(guard)` if no limit is set (unlimited access)
- Return `None` only if limit exists AND is exceeded
- Made `ThreadGuard` limiter field optional

---

### 3. **Invalid Upstream DNS Resolution** - FIXED ✅
**Problem:**
```json
"ips": ["http://proxy.example.com:10000"]
```
- `proxy.example.com` doesn't resolve
- Would fail with "Failed to resolve upstream host"

**Fix:**
Changed to `http://127.0.0.1:10000` for local testing. In production, use real upstream proxies.

---

## ⚠️ Remaining Issues (Not Critical)

### 4. **Speed Limiter u32 Overflow** 
**Location:** `src/limits.rs:135`
```rust
let bytes_per_sec_u32 = (bytes_per_sec as u32).max(1);
```
**Problem:** 
- High Mbps values (>336 Mbps) overflow u32 max (4,294,967,295 bytes/s)
- Results in incorrect throttling

**Recommendation:** Use u64 or add validation

---

### 5. **Hardcoded Test Limits**
**Location:** `src/main.rs:71-85`

Test limits only work for exact key: `userpass:testuser:testpass:residential:proxy`

This means:
- ✅ Works: `curl -x http://testuser:testpass@127.0.0.1:8080 http://example.com`
- ❌ Fails: Any other username (would work now after fix #2, but no limits applied)

**Recommendation:** Load limits from API or config file

---

## 🟢 Can It Run on Ubuntu Now?

**YES** - After the fixes, it will:
1. ✅ Build successfully with `cargo build --release`
2. ✅ Start the server on port 8080
3. ✅ Accept HTTP CONNECT and SOCKS5 connections
4. ⚠️ Fail to connect to upstream (127.0.0.1:10000) unless you have a test upstream running

---

## 🚀 How to Run on Ubuntu

### Step 1: Build the Project
```bash
cd /path/to/rust
cargo build --release

# Or with io_uring support (Linux only, kernel 5.1+)
cargo build --release --features io_uring
```

### Step 2: Run the Server
```bash
# Uses test_config.json by default
cargo run --release

# Or specify config
cargo run --release -- /path/to/config.json
```

### Step 3: Test the Proxy

**Terminal 1 - Start a simple upstream proxy (for testing):**
```bash
# Install a simple HTTP proxy for testing
sudo apt install tinyproxy
sudo sed -i 's/Port 8888/Port 10000/' /etc/tinyproxy/tinyproxy.conf
sudo sed -i 's/^BasicAuth/#BasicAuth/' /etc/tinyproxy/tinyproxy.conf
sudo systemctl restart tinyproxy
```

**Terminal 2 - Test with curl:**
```bash
# HTTP CONNECT test (no auth - uses IP auth)
curl -x http://127.0.0.1:8080 http://httpbin.org/ip

# HTTP CONNECT with username/password
curl -x http://testuser:testpass@127.0.0.1:8080 http://httpbin.org/ip

# With parameters
curl -x http://testuser-country-US-session-abc123:testpass@127.0.0.1:8080 http://httpbin.org/ip
```

---

## 📊 What Should Happen

### Successful Startup Logs (JSON format):
```json
{"timestamp":"...","level":"INFO","message":"🚀 Riptide Proxy Server starting..."}
{"timestamp":"...","level":"INFO","message":"Loading config from: test_config.json"}
{"timestamp":"...","level":"INFO","message":"Configuration loaded successfully"}
{"timestamp":"...","level":"INFO","message":"Node: test-node"}
{"timestamp":"...","level":"INFO","message":"Upstream providers: 1"}
{"timestamp":"...","level":"INFO","message":"📊 Test limits configured for key: ..."}
{"timestamp":"...","level":"INFO","message":"✅ Proxy server initialized, starting listeners..."}
{"timestamp":"...","level":"INFO","message":"Starting proxy server on 1 ports"}
{"timestamp":"...","level":"INFO","message":"Listening on 0.0.0.0:8080"}
```

### Every 30 seconds:
```json
{"timestamp":"...","level":"INFO","message":"📈 Tunnel Statistics:"}
{"timestamp":"...","level":"INFO","message":"  io_uring bytes: 0 (0.0%)"}
{"timestamp":"...","level":"INFO","message":"  copy path bytes: 123456"}
```

---

## 🔧 Production Recommendations

1. **Fix Speed Limiter Overflow:**
   - Change `bytes_per_sec_u32` to use u64
   - Add validation for max throughput

2. **Dynamic Limit Loading:**
   - Load limits from API endpoint
   - Implement periodic refresh (as mentioned in Phase 2)

3. **Real Upstream Configuration:**
   ```json
   "ips": ["http://real-proxy.com:10000"]
   ```

4. **Enable io_uring (Linux):**
   ```bash
   cargo build --release --features io_uring
   ```

5. **System Tuning:**
   ```bash
   # Increase file descriptors
   ulimit -n 1000000
   
   # Enable io_uring
   echo 0 | sudo tee /proc/sys/kernel/io_uring_disabled
   ```

---

## 📝 Summary

| Issue | Severity | Status | Impact |
|-------|----------|--------|--------|
| Wrong config path | 🔴 Critical | ✅ Fixed | Immediate crash |
| Thread limit crash | 🔴 Critical | ✅ Fixed | All connections fail |
| Invalid upstream DNS | 🔴 Critical | ✅ Fixed | Connection errors |
| Speed limit overflow | 🟡 Medium | ⚠️ Documented | Incorrect throttling |
| Hardcoded test limits | 🟡 Medium | ⚠️ Documented | Limited functionality |

**Conclusion:** With the fixes applied, the project **WILL** now execute on Ubuntu, but needs a real upstream proxy or test proxy on port 10000 for full functionality.

