#Requires -RunAsAdministrator
# 从 .bak 还原 Cursor 安装文件。请先在 Vibe 助手里对 Cursor「取消激活」并退出 Vibe，
# 否则 Vibe 可能再次改写这些文件。不会强制结束 Cursor 进程——改完后你自行完全退出再开即可。
$ErrorActionPreference = 'Stop'
$root = 'D:\Program Files\cursor\resources\app'
$files = @(
  'out\vs\workbench\workbench.desktop.main.js',
  'out\vs\workbench\workbench.glass.main.js',
  'extensions\cursor-always-local\dist\main.js',
  'extensions\cursor-agent-host\dist\main.js'
)
foreach ($f in $files) {
  $p = Join-Path $root $f
  $b = "$p.bak"
  if (-not (Test-Path -LiteralPath $b)) { throw "缺少备份: $b" }
  Copy-Item -LiteralPath $b -Destination $p -Force
  Write-Host "已还原 $f"
}
$sp = Join-Path $env:APPDATA 'Cursor\User\settings.json'
if (Test-Path -LiteralPath $sp) {
  $raw = Get-Content -LiteralPath $sp -Raw -Encoding UTF8
  $new = $raw -replace '"cursor\.general\.disableHttp2"\s*:\s*true', '"cursor.general.disableHttp2": false'
  if ($new -ne $raw) {
    Set-Content -LiteralPath $sp -Value $new -Encoding UTF8 -NoNewline
    Write-Host '已关闭 cursor.general.disableHttp2'
  }
}
Write-Host '完成。请退出 Vibe，并在方便时完全退出 Cursor 再重新打开。'
