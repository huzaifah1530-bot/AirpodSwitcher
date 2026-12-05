# Renders the Windows app's UI (desktop/src/ui) in headless Edge with mock
# state, for reviewing the design without running Hop.
#   powershell -ExecutionPolicy Bypass -File tools/ui-preview.ps1 -Sheet pairing -Out shot.png
param(
    [ValidateSet("", "pairing", "settings", "firewall", "forget", "paired")]
    [string]$Sheet = "",
    [string]$Scenario = "connected",
    [string]$Out = (Join-Path $env:TEMP "hop-preview.png"),
    [int]$Width = 470,
    [int]$Height = 780
)

$ui = Join-Path $PSScriptRoot "..\desktop\src\ui"
$html = [IO.File]::ReadAllText((Join-Path $ui "index.html"))
$css = [IO.File]::ReadAllText((Join-Path $ui "style.css"))
$js = [IO.File]::ReadAllText((Join-Path $ui "app.js"))

$now = [int][double]::Parse((Get-Date -UFormat %s))
$device = if ($Scenario -eq "none") { "null" } else {
    $connected = if ($Scenario -eq "away") { "false" } else { "true" }
    "{ id: 'a', name: 'Huzaifah\u2019s AirPods Pro', kind: 'airpods-pro', connected: $connected }"
}
$devices = if ($Scenario -eq "none") { "[]" } else { "[$device]" }
$phones = if ($Scenario -eq "fresh") { "[]" } else { "[{ id: 'p1', name: 'Huzaifah\u2019s iPhone', pairedAt: $($now - 7200), online: true }]" }
$firewall = if ($Scenario -eq "blocked") { "'blocked'" } else { "'allowed'" }
$public = if ($Scenario -eq "public") { "true" } else { "false" }

$mock = @"
<script>
window.__HOP__ = { mica: false, accent: '#0067c0', dev: true };
window.ipc = { postMessage: (m) => console.log('ipc', m) };
</script>
"@
$drive = @"
<script>
const state = {
  pcName: 'DESKTOP-S91GDTK', version: '1.1.0', mode: 'installed',
  location: 'C:\\Users\\Huzaifah\\AppData\\Local\\Programs\\Hop\\Hop.exe',
  dataDir: 'C:\\Users\\Huzaifah\\AppData\\Roaming\\Hop',
  listening: true, address: '192.168.1.106:47863',
  device: $device, devices: $devices, busy: null, pcPlaying: true, volume: 0.57,
  rules: { autoClaim: true, autoRelease: false, idleMinutes: 10, makeDefault: true },
  autostart: true, phones: $phones,
  pairing: $(if ($Sheet -eq "pairing") { "{ code: '482913', secondsLeft: 154, phoneName: 'Huzaifah\u2019s iPhone' }" } else { "null" }),
  firewall: $firewall, publicNetwork: $public,
};
hop.render(state);
const sheet = '$Sheet';
if (sheet === 'paired') { hop.event({ type: 'open', sheet: 'pairing' }); hop.event({ type: 'paired', name: 'Huzaifah\u2019s iPhone' }); }
else if (sheet) hop.event({ type: 'open', sheet });
</script>
"@

$page = $html.Replace("/*__CSS__*/", $css).Replace("/*__JS__*/", $js).Replace("<body>", "<body>$mock").Replace("</body>", "$drive</body>")
$file = Join-Path $env:TEMP "hop-preview.html"
[IO.File]::WriteAllText($file, $page, (New-Object System.Text.UTF8Encoding $false))

$edge = @("${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe", "$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $edge) { throw "Microsoft Edge not found" }
$profile = Join-Path $env:TEMP "hop-preview-profile"
& $edge --headless=new --disable-gpu --hide-scrollbars --force-dark-mode --user-data-dir="$profile" `
    --window-size="$Width,$Height" --virtual-time-budget=2500 --screenshot="$Out" "file:///$($file.Replace('\','/'))" 2>$null | Out-Null
Start-Sleep -Milliseconds 300
if (Test-Path $Out) { Write-Output "Saved $Out" } else { throw "Edge didn't write a screenshot" }
