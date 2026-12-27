<#
.SYNOPSIS
  一键构建 BiliLiveCut 完整桌面版：随包 Python 3.12、离线依赖包、FFmpeg/FFprobe、打补丁启动器与 Tauri 外壳。

.DESCRIPTION
  完整构建桌面分发目录（不提供 Lite 版），默认启用国内网络镜像（可用 -OfficialNetwork 切换为官方源）：
  - uv / pip 走阿里云 PyPI 镜像，并绕过系统里残留的 WinINet 代理设置；
  - npm 走 npmmirror；
  - crates.io 走 rsproxy 镜像（desktop\src-tauri\.cargo\config.toml）。

  产物：desktop\release\BiliLiveCut-GUI\
      BiliLiveCut-GUI.exe         Tauri 桌面外壳
      BiliLiveCut-Portable.exe    带宿主协议补丁的上游启动器
      portable-python\            随包可迁移 Python 3.12（支持 venv）
      vendor\wheels\              离线 Python 运行依赖（严格 SHA-256 校验）
      bin\ffmpeg.exe / ffprobe.exe
      LICENSE.txt / checksums.json / 使用说明.txt
      （可选 -WithEnginePack）BiliLiveCut-EnginePack-*.zip

.PARAMETER SkipBundle
  跳过上游 Full 运行时包构建（已有 packaging\portable\dist\full\*.zip 时）。
.PARAMETER SkipGui
  跳过 Tauri 外壳构建。
.PARAMETER WithEnginePack
  同步构建并随包放入离线语音模型包（BiliLiveCut-EnginePack-*.zip），实现首次启动完全免联网。
.PARAMETER Zip
  组装完成后生成 desktop\release\BiliLiveCut-GUI-x64.zip 与 SHA256SUMS.txt。
.PARAMETER Fresh
  强制重建 bootstrap wheels、Payload、Python/FFmpeg/wheels 缓存、Full 运行时包与前端依赖。
.PARAMETER Debug
  构建调试版外壳（tauri build --debug），便于排查问题。
.PARAMETER OfficialNetwork
  使用官方 PyPI / npm 源，不注入国内镜像和 NO_PROXY=* 覆盖。
.PARAMETER PythonDir
  显式指定用于随包打包的可迁移 Python 3.12 安装目录（留空时自动通过 uv 获取）。

.EXAMPLE
  pwsh desktop\scripts\build.ps1
.EXAMPLE
  pwsh desktop\scripts\build.ps1 -Zip
.EXAMPLE
  pwsh desktop\scripts\build.ps1 -SkipBundle -Debug
#>
[CmdletBinding()]
param(
  [switch]$SkipBundle,
  [switch]$SkipGui,
  [switch]$WithEnginePack,
  [switch]$Zip,
  [switch]$Fresh,
  [switch]$Debug,
  [switch]$OfficialNetwork,
  [string]$PythonDir = ""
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
  $env:PIP_INDEX_URL = "https://mirrors.aliyun.com/pypi/simple/"
  $env:PIP_TRUSTED_HOST = "mirrors.aliyun.com"
  $env:npm_config_registry = "https://registry.npmmirror.com"
}
# 构建启动器不需要编译 C / Rust 扩展；Payload 会在自己的暂存目录里编译原生模块。
$env:BLC_SKIP_C_EXTENSIONS = "1"
$env:BLC_SKIP_RUST_EXTENSION = "1"

function Step($title) {
  Write-Host ""
  Write-Host "==> $title" -ForegroundColor Cyan
}

function Test-ValidPython312Root([string]$Root) {
  if ([string]::IsNullOrWhiteSpace($Root)) { return $false }
  if ($Root -match 'WindowsApps|\\\.venv($|\\)') { return $false }
  $pyExe = Join-Path $Root "python.exe"
  $venvDir = Join-Path $Root "Lib\venv"
  $dllsDir = Join-Path $Root "DLLs"
  return (Test-Path -LiteralPath $pyExe -PathType Leaf) -and
         (Test-Path -LiteralPath $venvDir -PathType Container) -and
         (Test-Path -LiteralPath $dllsDir -PathType Container)
}

function Try-UvPythonFind([string[]]$FindArgs) {
  $prevEAP = $ErrorActionPreference
  $ErrorActionPreference = "Continue"
  try {
    $out = (& uv python find @FindArgs 2>$null | Select-Object -First 1)
    if ($LASTEXITCODE -eq 0 -and $out) {
      return $out.Trim()
    }
    return ""
  } finally {
    $ErrorActionPreference = $prevEAP
  }
}

function Resolve-RelocatablePython312([string]$ExplicitDir) {
  if (-not [string]::IsNullOrWhiteSpace($ExplicitDir)) {
    $resolved = (Resolve-Path -LiteralPath $ExplicitDir).Path
    if (-not (Test-ValidPython312Root $resolved)) {
      throw "指定的 PythonDir 不是完整的可迁移 Python 3.12 目录（缺少 python.exe / Lib\venv / DLLs）：$resolved"
    }
    return $resolved
  }

  # 优先使用 uv 托管的独立 CPython 3.12（干净无第三方污染、天然可迁移）。
  $candidates = @()
  $managed = Try-UvPythonFind @("--managed-python", "3.12")
  if ($managed) { $candidates += $managed }
  $anyPy = Try-UvPythonFind @("3.12")
  if ($anyPy) { $candidates += $anyPy }

  foreach ($exe in $candidates) {
    if (Test-Path -LiteralPath $exe -PathType Leaf) {
      $root = Split-Path -Parent (Resolve-Path -LiteralPath $exe).Path
      if (Test-ValidPython312Root $root) {
        return $root
      }
    }
  }

  Step "安装独立 Python 3.12（供随包嵌入）"
  & uv python install 3.12
  if ($LASTEXITCODE -ne 0) { throw "uv 安装 Python 3.12 失败" }
  $managed = Try-UvPythonFind @("--managed-python", "3.12")
  if (-not $managed) {
    throw "安装后仍未找到 uv 托管的 Python 3.12"
  }
  $root = Split-Path -Parent (Resolve-Path -LiteralPath $managed).Path
  if (-not (Test-ValidPython312Root $root)) {
    throw "uv 托管的 Python 3.12 目录结构不完整：$root"
  }
  return $root
}

function Test-WheelhouseComplete([string]$PyExe, [string]$LocksDir, [string]$WheelsDir) {
  if (-not (Test-Path -LiteralPath $WheelsDir -PathType Container)) { return $false }
  $script = @'
import pathlib, re, sys
locks_dir = pathlib.Path(sys.argv[1])
wheels_dir = pathlib.Path(sys.argv[2])
expected = set()
for abi in ("311", "312"):
    lock = locks_dir / f"requirements-runtime-py{abi}-win-x64.lock"
    for line in lock.read_text(encoding="utf-8").splitlines():
        m = re.fullmatch(r"[a-z0-9.-]+==\S+ --hash=sha256:[0-9a-f]{64}  # ([^/\\:\s]+\.whl)", line)
        if m:
            expected.add(m.group(1))
actual = {p.name for p in wheels_dir.glob("*.whl")}
sys.exit(0 if actual == expected and len(expected) >= 110 else 1)
'@
  & $PyExe -c $script $LocksDir $WheelsDir
  return ($LASTEXITCODE -eq 0)
}

if (-not $SkipBundle) {
  Step "准备 PyInstaller 与完整包构建环境 (Python 3.12)"
  if (-not (Test-Path $VenvPython)) {
    Push-Location $Portable
    try {
      uv venv --python 3.12 .venv
      if ($LASTEXITCODE -ne 0) { throw "创建构建虚拟环境失败" }
    } finally { Pop-Location }
  }
  uv pip install --python $VenvPython -e "$Repo[web,llm]" pyinstaller "pip==26.3" "setuptools==84.2.1" "wheel==0.48.0"
  if ($LASTEXITCODE -ne 0) { throw "构建依赖安装失败" }

  $Bootstrap = Join-Path $Portable "dist\bootstrap-wheels"
  if ($Fresh -or -not (Test-Path (Join-Path $Bootstrap "*.whl"))) {
    Step "构建引导依赖包（bootstrap wheels）"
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

  $PortablePyDir = Join-Path $Repo "portable-python"
  $PortablePyExe = Join-Path $PortablePyDir "python.exe"
  if ($Fresh -or -not (Test-Path -LiteralPath $PortablePyExe -PathType Leaf)) {
    Step "准备随包 Python 3.12（portable-python）"
    $srcPython = Resolve-RelocatablePython312 $PythonDir
    Write-Host "  来源：$srcPython"
    if (Test-Path -LiteralPath $PortablePyDir) {
      Remove-Item -LiteralPath $PortablePyDir -Recurse -Force
    }
    New-Item -ItemType Directory -Path $PortablePyDir -Force | Out-Null
    Get-ChildItem -LiteralPath $srcPython -Force | Copy-Item -Destination $PortablePyDir -Recurse -Force
  }
  & $PortablePyExe -c "import sys, venv, ensurepip; assert sys.version_info[:2] == (3, 12), sys.version; print('  Python OK:', sys.version.splitlines()[0])"
  if ($LASTEXITCODE -ne 0) { throw "随包 Python 3.12 校验失败（必须可执行且包含 venv/ensurepip）" }

  $BinDir = Join-Path $Repo "bin"
  $FfmpegExe = Join-Path $BinDir "ffmpeg.exe"
  $FfprobeExe = Join-Path $BinDir "ffprobe.exe"
  if ($Fresh -or -not (Test-Path -LiteralPath $FfmpegExe -PathType Leaf) -or -not (Test-Path -LiteralPath $FfprobeExe -PathType Leaf)) {
    Step "下载并校验随包 FFmpeg / FFprobe"
    & $VenvPython (Join-Path $Repo "scripts\download_release_ffmpeg.py") --output-dir $BinDir
    if ($LASTEXITCODE -ne 0) { throw "FFmpeg 下载或校验失败" }
  }

  $LocksDir = Join-Path $Portable "locks"
  $WheelsDir = Join-Path $Repo "vendor\wheels"
  if ($Fresh -or -not (Test-WheelhouseComplete $VenvPython $LocksDir $WheelsDir)) {
    Step "下载离线 Python 依赖包（py3.11 + py3.12 哈希锁定）"
    if (Test-Path -LiteralPath $WheelsDir) {
      Remove-Item -LiteralPath $WheelsDir -Recurse -Force
    }
    New-Item -ItemType Directory -Path $WheelsDir -Force | Out-Null
    $PipCache = Join-Path $env:TEMP "blc-pip-cache"
    $SourceWheels = (Resolve-Path -LiteralPath $Bootstrap).Path

    & $VenvPython -m pip download --require-hashes --cache-dir $PipCache `
      -r (Join-Path $LocksDir "requirements-runtime-py311-win-x64.lock") `
      -d $WheelsDir --only-binary=:all: --platform win_amd64 `
      --python-version 3.11 --implementation cp --abi cp311 --find-links $SourceWheels
    if ($LASTEXITCODE -ne 0) { throw "Python 3.11 离线依赖下载失败" }

    & $VenvPython -m pip download --require-hashes --cache-dir $PipCache `
      -r (Join-Path $LocksDir "requirements-runtime-py312-win-x64.lock") `
      -d $WheelsDir --only-binary=:all: --platform win_amd64 `
      --python-version 3.12 --implementation cp --abi cp312 --find-links $SourceWheels
    if ($LASTEXITCODE -ne 0) { throw "Python 3.12 离线依赖下载失败" }

    if (-not (Test-WheelhouseComplete $VenvPython $LocksDir $WheelsDir)) {
      throw "离线依赖目录校验未通过：$WheelsDir"
    }
  }

  Step "校验并生成 Full 完整运行时包"
  Push-Location $Portable
  try {
    & $VenvPython build_full_bundle.py
    if ($LASTEXITCODE -ne 0) { throw "Full 完整包构建失败" }
  } finally { Pop-Location }

  if ($WithEnginePack) {
    $ExistingPack = Get-ChildItem (Join-Path $Portable "dist\engine-pack\BiliLiveCut-EnginePack-*.zip") -ErrorAction SilentlyContinue |
      Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($Fresh -or -not $ExistingPack) {
      Step "构建离线语音模型包（Engine Pack）"
      Push-Location $Portable
      try {
        & $VenvPython build_engine_pack.py
        if ($LASTEXITCODE -ne 0) { throw "Engine Pack 构建失败" }
      } finally { Pop-Location }
    }
  }
}

if (-not $SkipGui) {
  Step "构建 Tauri 桌面外壳"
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

Step "组装完整版分发目录"
$Release = Join-Path $Desktop "release\BiliLiveCut-GUI"
New-Item -ItemType Directory -Force -Path $Release | Out-Null

$FullZip = Get-ChildItem (Join-Path $Portable "dist\full\BiliLiveCut-Portable-Full-*.zip") -ErrorAction SilentlyContinue |
  Sort-Object LastWriteTime -Descending |
  Select-Object -First 1
if (-not $SkipBundle -and -not $FullZip) {
  throw "未找到已构建的 Full 运行时包：$Portable\dist\full"
}
if ($FullZip -and (-not $SkipBundle -or -not (Test-Path (Join-Path $Release "BiliLiveCut-Portable.exe")))) {
  $Stage = Join-Path $env:TEMP ("blc-full-stage-" + [guid]::NewGuid().ToString("N"))
  New-Item -ItemType Directory -Path $Stage -Force | Out-Null
  try {
    Expand-Archive -LiteralPath $FullZip.FullName -DestinationPath $Stage -Force
    $BundleRoot = Get-ChildItem -LiteralPath $Stage -Directory |
      Where-Object { $_.Name -like "BiliLiveCut-Portable-Full-*" } |
      Select-Object -First 1
    if (-not $BundleRoot) {
      throw "Full 运行时包结构异常（缺少根目录）：$($FullZip.FullName)"
    }

    # 清理旧运行时文件，避免残留历史启动器或过期依赖包。
    Get-ChildItem (Join-Path $Release "BiliLiveCut-Portable*.exe") -ErrorAction SilentlyContinue | Remove-Item -Force
    foreach ($dirName in @("portable-python", "vendor", "bin")) {
      $targetDir = Join-Path $Release $dirName
      if (Test-Path -LiteralPath $targetDir) {
        Remove-Item -LiteralPath $targetDir -Recurse -Force
      }
    }
    foreach ($fileName in @("README.txt", "LICENSE.txt", "checksums.json")) {
      $targetFile = Join-Path $Release $fileName
      if (Test-Path -LiteralPath $targetFile) {
        Remove-Item -LiteralPath $targetFile -Force
      }
    }

    foreach ($item in @("BiliLiveCut-Portable.exe", "portable-python", "vendor", "bin", "LICENSE.txt", "checksums.json")) {
      $srcItem = Join-Path $BundleRoot.FullName $item
      if (-not (Test-Path -LiteralPath $srcItem)) {
        throw "Full 运行时包缺少必需项：$item"
      }
      Copy-Item -LiteralPath $srcItem -Destination $Release -Recurse -Force
    }
  } finally {
    Remove-Item -LiteralPath $Stage -Recurse -Force -ErrorAction SilentlyContinue
  }
}

$Profile = if ($Debug) { "debug" } else { "release" }
$GuiExe = Get-ChildItem (Join-Path $Desktop "src-tauri\target\$Profile\*.exe") -ErrorAction SilentlyContinue |
  Where-Object { $_.Name -notmatch "build-script|deps" } |
  Sort-Object LastWriteTime -Descending |
  Select-Object -First 1
if (-not $SkipGui -and -not $GuiExe) {
  throw "未找到已构建的 Tauri 可执行文件：$Desktop\src-tauri\target\$Profile"
}
if ($GuiExe) {
  Copy-Item -LiteralPath $GuiExe.FullName -Destination (Join-Path $Release "BiliLiveCut-GUI.exe") -Force
}

if ($WithEnginePack) {
  $Pack = Get-ChildItem (Join-Path $Portable "dist\engine-pack\BiliLiveCut-EnginePack-*.zip") -ErrorAction SilentlyContinue |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1
  if (-not $Pack) {
    throw "已指定 -WithEnginePack，但未找到 Engine Pack：$Portable\dist\engine-pack"
  }
  Get-ChildItem (Join-Path $Release "BiliLiveCut-EnginePack-*.zip") -ErrorAction SilentlyContinue | Remove-Item -Force
  Copy-Item -LiteralPath $Pack.FullName -Destination $Release -Force
}

Copy-Item -LiteralPath (Join-Path $Desktop "scripts\使用说明.txt") -Destination $Release -Force

# 校验最终分发目录的完整包必需组件。
foreach ($required in @(
  "BiliLiveCut-GUI.exe",
  "BiliLiveCut-Portable.exe",
  "portable-python\python.exe",
  "bin\ffmpeg.exe",
  "bin\ffprobe.exe",
  "使用说明.txt"
)) {
  if (-not (Test-Path -LiteralPath (Join-Path $Release $required) -PathType Leaf)) {
    throw "完整版分发目录缺少必需文件：$required"
  }
}
$ReleaseWheelCount = @(Get-ChildItem (Join-Path $Release "vendor\wheels\*.whl") -ErrorAction SilentlyContinue).Count
if ($ReleaseWheelCount -lt 100) {
  throw "完整版分发目录的离线依赖包不完整（仅 $ReleaseWheelCount 个 wheel）"
}

if ($Zip) {
  Step "打包完整版 ZIP 压缩包"
  $ReleaseParent = Split-Path -Parent $Release
  $ZipPath = Join-Path $ReleaseParent "BiliLiveCut-GUI-x64.zip"
  if (Test-Path -LiteralPath $ZipPath) { Remove-Item -LiteralPath $ZipPath -Force }

  $ZipPython = if (Test-Path -LiteralPath $VenvPython -PathType Leaf) { $VenvPython } else { (Get-Command python -ErrorAction SilentlyContinue).Source }
  if ($ZipPython) {
    $zipScript = @'
import hashlib, pathlib, sys, zipfile
src = pathlib.Path(sys.argv[1]).resolve()
dst = pathlib.Path(sys.argv[2]).resolve()
with zipfile.ZipFile(dst, "w", compression=zipfile.ZIP_DEFLATED, allowZip64=True) as zf:
    for path in sorted(src.rglob("*")):
        if path.is_file():
            zf.write(path, path.relative_to(src.parent).as_posix())
with dst.open("rb") as f:
    digest = hashlib.file_digest(f, "sha256").hexdigest()
(dst.parent / "SHA256SUMS.txt").write_text(f"{digest}  {dst.name}\n", encoding="utf-8")
print(f"  ZIP OK: {dst.name} ({dst.stat().st_size / 1024 / 1024:.1f} MB)")
print(f"  SHA256: {digest}")
'@
    & $ZipPython -c $zipScript $Release $ZipPath
    if ($LASTEXITCODE -ne 0) { throw "打包 ZIP 失败" }
  } else {
    Compress-Archive -Path $Release -DestinationPath $ZipPath -Force
    $hash = (Get-FileHash -LiteralPath $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    Set-Content -LiteralPath (Join-Path $ReleaseParent "SHA256SUMS.txt") -Value "$hash  BiliLiveCut-GUI-x64.zip" -Encoding utf8
  }
}

Write-Host ""
Write-Host "完成：$Release（含 $ReleaseWheelCount 个离线依赖包）" -ForegroundColor Green
Get-ChildItem -LiteralPath $Release | ForEach-Object {
  if ($_.PSIsContainer) {
    $size = (Get-ChildItem -LiteralPath $_.FullName -Recurse -File -ErrorAction SilentlyContinue | Measure-Object -Property Length -Sum).Sum
    Write-Host ("  {0,-40} {1,8:N1} MB  [目录]" -f ($_.Name + "\"), ($size / 1MB))
  } else {
    Write-Host ("  {0,-40} {1,8:N1} MB" -f $_.Name, ($_.Length / 1MB))
  }
}
