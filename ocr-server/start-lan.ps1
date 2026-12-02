# OCR 服务端 · 局域网一键启动
#
# 用法：
#   powershell -ExecutionPolicy Bypass -File start-lan.ps1
#   powershell -ExecutionPolicy Bypass -File start-lan.ps1 -PortableDir "D:\OCR-Pix2Text-Portable"
#
# 做四件事：
#   1) 需要时自动提权（放行防火墙要管理员）；
#   2) 放行 TCP 8891（专用/域网络）；
#   3) 启动 Pix2Text 服务（--lan，监听 0.0.0.0）；
#   4) 打印局域网里其他设备该填的地址。

param(
    [string]$PortableDir = "",
    [int]$Port = 8891
)

$here = Split-Path -Parent $MyInvocation.MyCommand.Path

function Test-Admin {
    ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

if (-not (Test-Admin)) {
    Write-Host "需要管理员权限放行防火墙，正在提权…" -ForegroundColor Yellow
    $argsList = @('-NoProfile','-ExecutionPolicy','Bypass','-File',"`"$($MyInvocation.MyCommand.Path)`"",'-Port',$Port)
    if ($PortableDir) { $argsList += @('-PortableDir', "`"$PortableDir`"") }
    Start-Process powershell -Verb RunAs -ArgumentList $argsList
    exit
}

# ---------- 选 Python ----------
$py = ""
$work = $here
if ($PortableDir) {
    $PortableDir = (Resolve-Path $PortableDir).Path
    $pyExe = Join-Path $PortableDir 'runtime\python.exe'
    if (-not (Test-Path $pyExe)) {
        Write-Host "没找到 $pyExe —— 便携包目录不对？" -ForegroundColor Red
        Read-Host "回车退出"; exit
    }
    # 把本仓库的服务端文件覆盖进便携包（包里那份可能是旧版）
    Copy-Item (Join-Path $here 'service.py')       (Join-Path $PortableDir 'service.py') -Force
    Copy-Item (Join-Path $here 'invoice_parse.py') (Join-Path $PortableDir 'invoice_parse.py') -Force
    $py = $pyExe
    $work = $PortableDir
    Write-Host "✓ 已把 service.py / invoice_parse.py 同步到便携包" -ForegroundColor Green
} else {
    $cand = Get-Command python -ErrorAction SilentlyContinue
    if (-not $cand) { Write-Host "没找到 python，或请用 -PortableDir 指定便携包目录" -ForegroundColor Red; Read-Host "回车退出"; exit }
    $py = $cand.Source
    Write-Host "用系统 Python：$py" -ForegroundColor Green
}

# ---------- 防火墙 ----------
$ruleName = "DSH OCR $Port"
Get-NetFirewallRule -DisplayName $ruleName -ErrorAction SilentlyContinue | Remove-NetFirewallRule -ErrorAction SilentlyContinue
netsh advfirewall firewall add rule name="$ruleName" dir=in action=allow protocol=TCP localport=$Port profile=private,domain | Out-Null
Write-Host "✓ 已放行 TCP $Port（专用/域网络）" -ForegroundColor Green

# ---------- 启动 ----------
$busy = Get-NetTCPConnection -LocalPort $Port -State Listen -ErrorAction SilentlyContinue
if ($busy) {
    Write-Host "端口 $Port 已在监听，直接用即可。" -ForegroundColor Yellow
} else {
    Write-Host "正在启动 OCR 服务（首次加载模型 1~2 分钟）…" -ForegroundColor Yellow
    Start-Process $py -ArgumentList @('service.py','--lan','--host','0.0.0.0') -WorkingDirectory $work -WindowStyle Hidden
    for ($i = 0; $i -lt 40; $i++) {
        Start-Sleep -Seconds 5
        try {
            $r = Invoke-WebRequest "http://127.0.0.1:$Port/health" -TimeoutSec 5 -UseBasicParsing
            if ($r.StatusCode -eq 200) { Write-Host "✓ 服务已就绪（约 $($i*5) 秒）" -ForegroundColor Green; break }
        } catch { }
    }
}

# ---------- 打印地址 ----------
$ips = @()
try {
    $ips = Get-NetIPAddress -AddressFamily IPv4 |
        Where-Object { $_.IPAddress -notlike '127.*' -and $_.IPAddress -notlike '169.254.*' } |
        Select-Object -ExpandProperty IPAddress -Unique
} catch {}

Write-Host ""
Write-Host "其他设备把「设置 → OCR 服务 → 服务地址」填成下面任意一个：" -ForegroundColor Cyan
foreach ($ip in $ips) { Write-Host ("  http://{0}:{1}" -f $ip, $Port) }
Write-Host ""
Write-Host "验证：浏览器打开 http://<上面IP>:$Port/health 应返回 JSON。"
Write-Host "停止：任务管理器结束监听 $Port 的 python.exe。"
Read-Host "回车退出"
