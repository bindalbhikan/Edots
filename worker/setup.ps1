# One-time setup: deploy the Worker, store its secrets, point the Telegram bot at it.
# Run in your own PowerShell window from this folder:  .\setup.ps1
# Secrets are read from the project .env (bot token, chat id) and typed GitHub token;
# nothing is printed to the screen.
# -FromClipboard reads the GitHub token from the clipboard (then clears it) instead of prompting.

param([switch]$FromClipboard)

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

function Read-EnvValue($file, $key) {
    $line = Get-Content $file | Where-Object { $_ -match "^\s*$key\s*=" } | Select-Object -First 1
    if (-not $line) { throw "$key not found in $file" }
    ($line -split "=", 2)[1].Trim().Trim('"').Trim("'")
}

function Put-Secret($name, $value) {
    # Through a JSON file, not a pipe: PowerShell adds a line ending to piped text, and the
    # stored secret would then never match (a webhook secret ending in "
" makes every update 403).
    $file = Join-Path $env:TEMP "bindal-secret.json"
    [IO.File]::WriteAllText($file, (@{ $name = $value } | ConvertTo-Json -Compress))
    try {
        npx.cmd --yes wrangler secret bulk $file | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "wrangler secret put $name failed" }
    } finally {
        Remove-Item $file -Force -ErrorAction SilentlyContinue
    }
    Write-Host "  secret $name saved"
}

$envFile  = Join-Path $PSScriptRoot "..\.env"
$botToken = Read-EnvValue $envFile "TELEGRAM_BOT_TOKEN"
$chatId   = Read-EnvValue $envFile "TELEGRAM_CHAT_ID"

Write-Host "1/4 Cloudflare login (browser will open if needed)..."
$who = npx.cmd --yes wrangler whoami 2>&1 | Out-String
if ($LASTEXITCODE -ne 0 -or $who -match "not authenticated") { npx.cmd --yes wrangler login }

Write-Host "2/4 Deploying Worker..."
$deploy = npx.cmd --yes wrangler deploy 2>&1 | Out-String
if ($LASTEXITCODE -ne 0) { Write-Host $deploy; throw "deploy failed" }
$url = [regex]::Match($deploy, "https://[\w.-]+\.workers\.dev").Value
if (-not $url) { Write-Host $deploy; throw "could not find workers.dev URL in deploy output" }
Write-Host "  deployed: $url"

Write-Host "3/4 Saving secrets..."
if ($FromClipboard) {
    $ghToken = (Get-Clipboard -Raw).Trim()
    if ($ghToken -notmatch '^(github_pat_|ghp_)\w+$') { throw "Clipboard does not hold a GitHub token - copy it and run again" }
    Set-Clipboard -Value " "
} else {
    $secure = Read-Host "Paste the GitHub fine-grained token (Actions: read & write on Ultron)" -AsSecureString
    $ghToken = [Runtime.InteropServices.Marshal]::PtrToStringBSTR([Runtime.InteropServices.Marshal]::SecureStringToBSTR($secure))
}
$webhookSecret = -join ((48..57) + (65..90) + (97..122) | Get-Random -Count 40 | ForEach-Object { [char]$_ })

Put-Secret "TELEGRAM_BOT_TOKEN" $botToken
Put-Secret "GITHUB_TOKEN" $ghToken
Put-Secret "WEBHOOK_SECRET" $webhookSecret
Put-Secret "ALLOWED_CHAT_IDS" $chatId

Write-Host "4/4 Connecting Telegram bot..."
$api = "https://api.telegram.org/bot$botToken"
$hook = Invoke-RestMethod -Method Post -Uri "$api/setWebhook" -ContentType "application/json" -Body (@{
    url = $url; secret_token = $webhookSecret; allowed_updates = @("message", "callback_query"); drop_pending_updates = $true
} | ConvertTo-Json)
Write-Host "  setWebhook: $($hook.description)"

# The bot's command list: the same as BOT_COMMANDS in src/worker.js (/start sets it again)
$commands = @(
    @{ command = "menu";      description = "Buttons for every portal and report" },
    @{ command = "status";    description = "Last run of each report" },
    @{ command = "sale";      description = "Daily sale (optional: today, or from to dates)" },
    @{ command = "salepic";   description = "Sale sheet photo (optional: YYYY-MM)" },
    @{ command = "vms";       description = "Myntra VMS (optional: dates, or erp)" },
    @{ command = "vmspic";    description = "VMS sheet photo (optional: YYYY-MM)" },
    @{ command = "ajiotat";   description = "AJIO TAT (optional: days)" },
    @{ command = "ajiospf";   description = "AJIO SPF (optional: dry, master)" },
    @{ command = "myntraspf"; description = "Myntra SPF master" },
    @{ command = "returns";   description = "Return analysis (optional: YYYY-MM)" },
    @{ command = "invretry";  description = "OMSGuru failed listings: push again (optional: dry)" },
    @{ command = "dashboard"; description = "Dashboard sign-in link (10 min)" },
    @{ command = "help";      description = "All commands, and how to ask eDots" }
)
Invoke-RestMethod -Method Post -Uri "$api/setMyCommands" -ContentType "application/json" -Body (@{ commands = $commands } | ConvertTo-Json -Depth 4) | Out-Null
Write-Host "  command list set"

Write-Host "`nDone. Send /start to the bot: the menu comes up; plain words go to eDots."
