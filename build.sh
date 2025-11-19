#!/bin/bash
# Build script for Riptide Proxy (Rust)

set -e

echo "🔨 Building Riptide Proxy (Rust)..."
echo ""

# Detect OS
OS=$(uname -s)
echo "OS: $OS"

# Build command
if [ "$OS" = "Linux" ]; then
    echo "Building with io_uring support for Linux..."
    cargo build --release --features io_uring
else
    echo "Building without io_uring (not Linux)..."
    cargo build --release
fi

echo ""
echo "✅ Build complete!"
echo ""
echo "Binary location:"
echo "  target/release/riptide"
echo ""
echo "Run with:"
echo "  ./target/release/riptide ../cmd/riptide/config.json"
echo ""
echo "Or install to system:"
echo "  sudo cp target/release/riptide /usr/local/bin/"
echo ""

