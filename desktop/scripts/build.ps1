<#
.SYNOPSIS
  一键构建 BiliLiveCut 桌面版：打补丁的 Portable Lite 启动器 + Tauri 外壳，并组装成可分发的文件夹。

.DESCRIPTION
  两条构建链路都被封装在这里，默认启用国内网络镜像（可用 -OfficialNetwork 切换为官方源）：
  - uv / pip 走阿里云 PyPI 镜像，并绕过系统里残留的 WinINet 代理设置；
  - npm 走 npmmirror；
  - crates.io 走 rsproxy 镜像（desktop\src-tauri\.cargo\config.toml）。

  产物：desktop\release\BiliLiveCut-GUI\
      BiliLiveCut-GUI.exe               Tauri 外壳
      BiliLiveCut-Portable-Lite-*.exe   带宿主协议补丁的启动器
      使用说明.txt

.PARAMETER SkipLite
  跳过启动器构建（已有 packaging\portable\dist\lite\*.exe 时）。
.PARAMETER SkipGui
  跳过 Tauri 外壳构建。
.PARAMETER Fresh
  强制重建 Payload、启动器与前端依赖。
.PARAMETER Debug
  构建调试版外壳（tauri build --debug），便于排查问题。
.PARAMETER OfficialNetwork
  使用官方 PyPI / npm 源，不注入国内镜像和 NO_PROXY=* 覆盖。

.EXAMPLE
  pwsh desktop\scripts\build.ps1
#>
[CmdletBinding()]
param(
  [switch]$SkipLite,
  [switch]$SkipGui,
  [switch]$Fresh,
  [switch]$Debug,
  [switch]$OfficialNetwork
)

$ErrorActionPreference = "Stop"
$Desktop = Split-Path -Parent $PSScriptRoot
$Repo = Split-Path -Parent $Desktop
$Portable = Join-Path $Repo "packaging\portable"
$VenvPython = Join-Path $Portable ".venv\Scripts\python.exe"

if (-not $OfficialNetwork) {
  # 国内网络：镜像 + 绕过 WinINet 里可能残留的代理设置（uv 会读取它）。
  $env:NO_PROXY = "*"
  $env:no_proxy = "*"
  $env:UV_DEFAULT_INDEX = "https://mirrors.aliyun.com/pypi/simple/"
  $env:npm_config_registry = "https://registry.npmmirror.com"
}
# 构建启动器不需要编译 C / Rust 扩展；Payload 会在自己的暂存目录里编译原生模块。
$env:BLC_SKIP_C_EXTENSIONS = "1"
$env:BLC_SKIP_RUST_EXTENSION = "1"

function Step($title) { Write-Host ""; Write-Host "==> $title" -ForegroundColor Cyan }

if (-not $SkipLite) {
  Step "准备 PyInstaller 构建环境 (Python 3.12)"
  if (-not (Test-Path $VenvPython)) {
    Push-Location $Portable
    try { uv venv --python 3.12 .venv } finally { Pop-Location }
  }
  uv pip install --python $VenvPython -e "$Repo[web,llm]" pyinstaller "setuptools==84.2.1" "wheel==0.48.0"
  if ($LASTEXITCODE -ne 0) { throw "构建依赖安装失败" }

  $Bootstrap = Join-Path $Portable "dist\bootstrap-wheels"
  if ($Fresh -or -not (Test-Path (Join-Path $Bootstrap "*.whl"))) {
    Step "构建 Lite bootstrap wheels"
    & $VenvPython (Join-Path $Repo "scripts\build_portable_runtime_wheels.py") --output-dir $Bootstrap --cache-dir (Join-Path $env:TEMP "blc-sdist-cache")
    if ($LASTEXITCODE -ne 0) { throw "bootstrap wheels 构建失败" }
  }

  $Payload = Join-Path $Portable "dist\payload\source_payload.zip"
  if ($Fresh -or -not (Test-Path $Payload)) {
    Step "构建源码 Payload（前端 npm ci/build + Rust 原生模块）"
    & $VenvPython (Join-Path $Portable "build_payload.py") --skip-reproducible
    if ($LASTEXITCODE -ne 0) { throw "Payload 构建失败" }
  }

  Step "PyInstaller 打包启动器"
  Push-Location $Portable
  try {
    & $VenvPython build_exe.py --without-engine-pack
    if ($LASTEXITCODE -ne 0) { throw "启动器打包失败" }
  } finally { Pop-Location }
}

if (-not $SkipGui) {
  Step "构建 Tauri 外壳"
  Push-Location $Desktop
  try {
    if ($Fresh -or -not (Test-Path "node_modules")) {
      npm ci --no-audit --no-fund
      if ($LASTEXITCODE -ne 0) { throw "npm ci 失败" }
    }
    $tauriArgs = @("run", "tauri", "--", "build")
    if ($Debug) { $tauriArgs += "--debug" }
    npm @tauriArgs
    if ($LASTEXITCODE -ne 0) { throw "Tauri 构建失败" }
  } finally { Pop-Location }
}

Step "组装分发目录"
$Release = Join-Path $Desktop "release\BiliLiveCut-GUI"
New-Item -ItemType Directory -Force -Path $Release | Out-Null

$Profile = if ($Debug) { "debug" } else { "release" }
$GuiExe = Get-ChildItem (Join-Path $Desktop "src-tauri\target\$Profile\*.exe") -ErrorAction SilentlyContinue |
  Where-Object { $_.Name -notmatch "build-script|deps" } |
  Sort-Object LastWriteTime -Descending |
  Select-Object -First 1
if (-not $SkipGui -and -not $GuiExe) {
  throw "未找到已构建的 Tauri 可执行文件：$Desktop\src-tauri\target\$Profile"
}
if ($GuiExe) {
  Copy-Item $GuiExe.FullName (Join-Path $Release "BiliLiveCut-GUI.exe") -Force
}

$Lite = Get-ChildItem (Join-Path $Portable "dist\lite\BiliLiveCut-Portable-Lite-*.exe") -ErrorAction SilentlyContinue |
  Sort-Object LastWriteTime -Descending |
  Select-Object -First 1
if (-not $SkipLite -and -not $Lite) {
  throw "未找到已构建的 Portable Lite 启动器：$Portable\dist\lite"
}
if ($Lite) {
  # 清理旧版本的 Lite 启动器，避免 locate_launcher 在多版本并存时选中过期文件。
  Get-ChildItem (Join-Path $Release "BiliLiveCut-Portable-Lite-*.exe") -ErrorAction SilentlyContinue | Remove-Item -Force
  Copy-Item $Lite.FullName $Release -Force
}

Copy-Item (Join-Path $Desktop "scripts\使用说明.txt") $Release -Force

Write-Host ""
Write-Host "完成：$Release" -ForegroundColor Green
Get-ChildItem $Release | ForEach-Object { Write-Host ("  {0,-48} {1,8:N1} MB" -f $_.Name, ($_.Length / 1MB)) }
