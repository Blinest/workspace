# 把 OCR 服务端打包成 exe（PyInstaller）
#
# 用法：
#   powershell -ExecutionPolicy Bypass -File build-exe.ps1 -PortableDir "C:\...\OCR-Pix2Text-Portable"
#   powershell -ExecutionPolicy Bypass -File build-exe.ps1                 # 用系统 Python + venv
#
# 产物：dist\OCRServer\OCRServer.exe（onedir，推荐）与 dist\OCRServer.zip
#
# 说明：
#   * Pix2Text 依赖 torch，产物大约 800 MB～1 GB，属正常；
#   * 模型（pix2text / cnocr / cnstd / Ultralytics 四个目录，约 400 MB）不打进 exe：
#     首次运行会联网下载到 %APPDATA%，或把便携包 userprofile\AppData\Roaming 下这四个目录拷过去即可离线。

param(
    [string]$PortableDir = "",
    [switch]$OneFile
)

$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path

# ---------- 1) 选解释器 ----------
if ($PortableDir) {
    $PortableDir = (Resolve-Path $PortableDir).Path
    $py = Join-Path $PortableDir 'runtime\python.exe'
    if (-not (Test-Path $py)) { throw "没找到 $py" }
    Write-Host "用便携包运行时：$py" -ForegroundColor Green
    # 便携包没有 pip 的话先引导一次
    & $py -m pip --version 2>$null | Out-Null
    if ($LASTEXITCODE -ne 0) {
        Write-Host "便携包运行时没有 pip，正在引导（首次约 1~3 分钟，取决于网速）…" -ForegroundColor Yellow
        $gp = Join-Path $env:TEMP 'get-pip.py'
        if (-not (Test-Path $gp)) { Invoke-WebRequest 'https://bootstrap.pypa.io/get-pip.py' -OutFile $gp -UseBasicParsing }
        & $py $gp --no-warn-script-location
    }
} else {
    $venv = Join-Path $here '.venv'
    if (-not (Test-Path (Join-Path $venv 'Scripts\python.exe'))) {
        Write-Host "创建 venv 并安装依赖（首次会下载 torch，比较久）…" -ForegroundColor Yellow
        python -m venv $venv
        & (Join-Path $venv 'Scripts\pip.exe') install -r (Join-Path $here 'requirements.txt')
    }
    $py = Join-Path $venv 'Scripts\python.exe'
}

# ---------- 2) 确保 PyInstaller ----------
& $py -c "import PyInstaller" 2>$null | Out-Null
if ($LASTEXITCODE -ne 0) {
    Write-Host "安装 PyInstaller…" -ForegroundColor Yellow
    # 国内网络直连 PyPI 往往超时，用清华镜像；装完失败再回退官方源
    & $py -m pip install --no-cache-dir -i https://pypi.tuna.tsinghua.edu.cn/simple pyinstaller
    if ($LASTEXITCODE -ne 0) { & $py -m pip install --no-cache-dir pyinstaller }
}

# ---------- 3) 打包 ----------
Set-Location $here
$argsList = @('-m','PyInstaller','--noconfirm','--clean')
if ($OneFile) { $argsList += @('--onefile') }
$argsList += 'ocr-server.spec'
Write-Host "开始打包（torch 很大，5~15 分钟）…" -ForegroundColor Yellow
& $py @argsList

# ---------- 4) 结果 ----------
$outDir = Join-Path $here 'dist\OCRServer'
if (-not (Test-Path $outDir)) { throw "打包失败：没找到 $outDir" }
$size = [math]::Round(((Get-ChildItem $outDir -Recurse -File | Measure-Object Length -Sum).Sum / 1MB), 0)
Write-Host "✓ 产物：$outDir（${size} MB）" -ForegroundColor Green
Write-Host "  启动：$outDir\OCRServer.exe --lan" -ForegroundColor Cyan

$zip = Join-Path $here 'dist\OCRServer.zip'
if (Test-Path $zip) { Remove-Item $zip -Force }
Write-Host "压缩成 $zip …"
Compress-Archive -Path (Join-Path $outDir '*') -DestinationPath $zip -CompressionLevel Optimal
Write-Host "✓ 已生成 $zip" -ForegroundColor Green
