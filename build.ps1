# 观影读记 · Rust 重制版 (MediaLog RS) 一键构建脚本
$ErrorActionPreference = "Continue"

$cargo = Get-Command cargo -ErrorAction SilentlyContinue
if (-not $cargo) {
    $fallback = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
    if (Test-Path $fallback) {
        $env:Path = (Join-Path $env:USERPROFILE ".cargo\bin") + ";" + $env:Path
    } else {
        Write-Host "未检测到 Rust 工具链，请先运行: winget install --id Rustlang.Rustup -e" -ForegroundColor Yellow
        exit 1
    }
}

Write-Host "[1/3] 运行单元测试 (cargo test)..." -ForegroundColor Cyan
cargo test

Write-Host "[2/3] 编译单文件发布版 (cargo build --release)..." -ForegroundColor Cyan
cargo build --release

Write-Host "[3/3] 打包至 dist\观影读记-Rust.exe..." -ForegroundColor Cyan
New-Item -ItemType Directory -Force -Path "dist" | Out-Null
Copy-Item -Force "target\release\medialog-rs.exe" "dist\观影读记-Rust.exe"

Write-Host "构建完成！可执行文件位于: dist\观影读记-Rust.exe" -ForegroundColor Green
