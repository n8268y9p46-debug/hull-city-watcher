@echo off
chcp 65001 >nul
set "CER=%~dp0certs\HullCityCN-CodeSign.cer"
set "EXE=%~dp0target\release\hull-city-watcher.exe"

echo ============================================================
echo   信任 Hull City CN 自签名代码证书并校验 EXE 签名
echo   证书指纹: CFC138F37DB44E90491F639726944466D6E539F3
echo ============================================================
echo.
echo 正在将证书添加到“受信任的根证书颁发机构”和“受信任的发布者”...
echo (如果弹出 Windows 安全警告框，请点击“是”确认)
echo.

net session >nul 2>&1
if %errorlevel%==0 (
    echo [检测到管理员权限] 正在写入本机 LocalMachine 信任库...
    certutil -addstore -f Root "%CER%"
    certutil -addstore -f TrustedPublisher "%CER%"
) else (
    echo [当前用户模式] 正在写入当前用户 CurrentUser 信任库...
    certutil -user -addstore Root "%CER%"
    certutil -user -addstore TrustedPublisher "%CER%"
)

echo.
echo 正在校验 hull-city-watcher.exe 数字签名状态...
powershell -NoProfile -ExecutionPolicy Bypass -Command "$s = Get-AuthenticodeSignature '%EXE%'; Write-Host ('签名状态: ' + $s.Status); Write-Host ('签发主体: ' + $s.SignerCertificate.Subject); Write-Host ('证书指纹: ' + $s.SignerCertificate.Thumbprint); if ($s.Status -eq 'Valid') { Write-Host '✅ 校验通过！该 EXE 已被本机完全信任。' -ForegroundColor Green } else { Write-Host ('⚠️ 当前状态: ' + $s.StatusMessage) -ForegroundColor Yellow }"
echo.
pause
