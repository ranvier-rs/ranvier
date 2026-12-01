param(
    [string]$EvidenceDir = ""
)

$ErrorActionPreference = "Stop"

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$ranvierRoot = (Resolve-Path (Join-Path $scriptDir "..")).Path
$workspaceRoot = (Resolve-Path (Join-Path $ranvierRoot "..")).Path

if ([string]::IsNullOrWhiteSpace($EvidenceDir)) {
    $EvidenceDir = Join-Path $workspaceRoot "docs/05_dev_plans/evidence"
}

New-Item -ItemType Directory -Path $EvidenceDir -Force | Out-Null

$stamp = Get-Date -Format "yyyyMMdd_HHmmss"
$appLog = Join-Path $EvidenceDir ("persistence_recovery_demo_smoke_" + $stamp + ".log")

Push-Location $ranvierRoot
try {
    cargo run -p persistence-recovery-demo *>&1 | Tee-Object -FilePath $appLog | Out-Null
} finally {
    Pop-Location
}

$requiredPatterns = @(
    'first run outcome: Recorded { result: Fault("payment_declined")',
    'same trace, corrected input: BlockedBeforeEffect { operation: ResumeInput, effect: NotInvoked',
    'trace order-1001 unchanged: true',
    'new trace, corrected input: Recorded { result: Next("tracking-1001"), completion: Confirmed',
    'completion: Some(Success)',
    '[compensate] trace=order-2001 transient failure, retry pending',
    'third run (compensation) outcome: Recorded { result: Fault("payment_declined")',
    'completion: Some(Compensated)'
)

foreach ($pattern in $requiredPatterns) {
    if (-not (Select-String -Path $appLog -Pattern $pattern -SimpleMatch)) {
        throw "Persistence recovery smoke failed. Missing expected pattern: $pattern"
    }
}

Write-Host "Persistence recovery smoke passed."
Write-Host "APP_LOG=$appLog"
