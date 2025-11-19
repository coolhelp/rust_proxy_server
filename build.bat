@echo off
REM Build script for Riptide Proxy (Rust) - Windows

echo Building Riptide Proxy (Rust)...
echo.

cargo build --release

echo.
echo Build complete!
echo.
echo Binary location:
echo   target\release\riptide.exe
echo.
echo Run with:
echo   target\release\riptide.exe ..\cmd\riptide\config.json
echo.

