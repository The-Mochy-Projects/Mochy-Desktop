#requires -Version 5.1
$ErrorActionPreference = "Stop"

$BridgePort = 18743
$Conductor = "https://conductor.monochrome.st"
$UserAgent = "Mochy/2.0 Desktop"
$script:Browser = $null
$script:DebugSocket = $null
$script:CdpId = 0
$script:Session = $null
$script:SessionExpires = 0

function Get-FreePort {
    $probe = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $probe.Start()
    try { return $probe.LocalEndpoint.Port } finally { $probe.Stop() }
}

function Find-Edge {
    $candidates = @(
        (Join-Path ${env:ProgramFiles(x86)} "Microsoft\Edge\Application\msedge.exe"),
        (Join-Path $env:ProgramFiles "Microsoft\Edge\Application\msedge.exe"),
        (Join-Path $env:LOCALAPPDATA "Microsoft\Edge\Application\msedge.exe")
    ) | Where-Object { $_ -and (Test-Path -LiteralPath $_) }
    if ($candidates.Count -eq 0) {
        throw "Microsoft Edge wasn't found. Install Edge and run this helper again."
    }
    return $candidates[0]
}

function Invoke-Cdp {
    param([string]$Method, [hashtable]$Parameters = @{})
    $script:CdpId++
    $id = $script:CdpId
    $message = @{ id = $id; method = $Method; params = $Parameters } | ConvertTo-Json -Depth 12 -Compress
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($message)
    $segment = [System.ArraySegment[byte]]::new($bytes)
    $script:DebugSocket.SendAsync($segment, [System.Net.WebSockets.WebSocketMessageType]::Text, $true, [System.Threading.CancellationToken]::None).GetAwaiter().GetResult()

    while ($true) {
        $buffer = New-Object byte[] 8192
        $stream = New-Object System.IO.MemoryStream
        try {
            do {
                $part = [System.ArraySegment[byte]]::new($buffer)
                $received = $script:DebugSocket.ReceiveAsync($part, [System.Threading.CancellationToken]::None).GetAwaiter().GetResult()
                if ($received.MessageType -eq [System.Net.WebSockets.WebSocketMessageType]::Close) {
                    throw "The challenge browser closed before it returned a token."
                }
                $stream.Write($buffer, 0, $received.Count)
            } while (-not $received.EndOfMessage)
            $reply = [System.Text.Encoding]::UTF8.GetString($stream.ToArray()) | ConvertFrom-Json
            if ($reply.id -eq $id) {
                if ($reply.error) { throw "The challenge browser rejected a request: $($reply.error.message)" }
                return $reply
            }
        } finally {
            $stream.Dispose()
        }
    }
}

function Get-TurnstileToken {
    $edge = Find-Edge
    $debugPort = Get-FreePort
    $profile = Join-Path $env:TEMP ("mochy-monochrome-" + [Guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $profile | Out-Null
    $script:Browser = Start-Process -FilePath $edge -PassThru -ArgumentList @(
        "--no-first-run",
        "--no-default-browser-check",
        "--remote-debugging-address=127.0.0.1",
        "--remote-debugging-port=$debugPort",
        "--user-data-dir=`"$profile`"",
        "--app=about:blank"
    )

    try {
        $target = $null
        $until = [DateTime]::UtcNow.AddSeconds(25)
        while (-not $target -and [DateTime]::UtcNow -lt $until) {
            try {
                $pages = Invoke-RestMethod -Uri "http://127.0.0.1:$debugPort/json/list" -TimeoutSec 2
                $target = $pages | Where-Object { $_.type -eq "page" } | Select-Object -First 1
            } catch { Start-Sleep -Milliseconds 250 }
        }
        if (-not $target) { throw "Couldn't connect to the temporary Edge challenge window." }

        $script:DebugSocket = [System.Net.WebSockets.ClientWebSocket]::new()
        $script:DebugSocket.ConnectAsync([Uri]$target.webSocketDebuggerUrl, [System.Threading.CancellationToken]::None).GetAwaiter().GetResult()
        [void](Invoke-Cdp "Page.enable")
        [void](Invoke-Cdp "Runtime.enable")

        $hook = @'
(()=>{let callback;Object.defineProperty(window,"onTurnstile",{configurable:true,get(){return callback},set(fn){if(typeof fn!=="function"){callback=fn;return}callback=function(){const ts=window.turnstile;if(ts&&typeof ts.render==="function"&&!ts.__mochyWrapped){const render=ts.render.bind(ts);ts.render=function(target,options){const previous=options&&options.callback;const wrapped=Object.assign({},options,{callback(token){window.__mochyTurnstileToken=token;if(typeof previous==="function")previous(token)}});return render(target,wrapped)};ts.__mochyWrapped=true}return fn.apply(this,arguments)}}});})();
'@
        [void](Invoke-Cdp "Page.addScriptToEvaluateOnNewDocument" @{ source = $hook })
        [void](Invoke-Cdp "Page.navigate" @{ url = "https://monochrome.st/challenge" })
        Write-Host "Complete the Monochrome challenge in the Edge window. The token stays on this computer."

        $until = [DateTime]::UtcNow.AddMinutes(5)
        while ([DateTime]::UtcNow -lt $until) {
            try {
                $answer = Invoke-Cdp "Runtime.evaluate" @{ expression = "window.__mochyTurnstileToken || ''"; returnByValue = $true }
                $token = $answer.result.result.value
            } catch {
                Start-Sleep -Milliseconds 500
                continue
            }
            if ($token -is [string] -and $token.Length -ge 20 -and $token.Length -le 8192) {
                return $token
            }
            Start-Sleep -Milliseconds 500
        }
        throw "The Turnstile challenge wasn't completed in time. Start the bridge again to retry."
    } finally {
        if ($script:DebugSocket) {
            try { $script:DebugSocket.Dispose() } catch {}
            $script:DebugSocket = $null
        }
        if ($script:Browser -and -not $script:Browser.HasExited) {
            Stop-Process -Id $script:Browser.Id -ErrorAction SilentlyContinue
        }
        $script:Browser = $null
        if (Test-Path -LiteralPath $profile) {
            Remove-Item -LiteralPath $profile -Recurse -Force
        }
    }
}

function New-ConductorSession {
    $token = Get-TurnstileToken
    $body = @{ token = $token } | ConvertTo-Json -Compress
    $reply = Invoke-RestMethod -Uri "$Conductor/session" -Method Post -ContentType "application/json" -UserAgent $UserAgent -Body $body -TimeoutSec 15
    if (-not $reply.session) { throw "Conductor didn't return a session. Restart the helper and try the challenge again." }
    $script:Session = [string]$reply.session
    $expiry = 0L
    if ($reply.expires) { [void][long]::TryParse([string]$reply.expires, [ref]$expiry) }
    if ($expiry -le [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()) {
        $expiry = [DateTimeOffset]::UtcNow.AddHours(1).ToUnixTimeSeconds()
    }
    $script:SessionExpires = $expiry
}

function Get-QueryValue {
    param([string]$Query, [string]$Name)
    foreach ($pair in $Query.TrimStart("?").Split("&")) {
        $at = $pair.IndexOf("=")
        if ($at -lt 0) { continue }
        $key = [System.Net.WebUtility]::UrlDecode($pair.Substring(0, $at))
        if ($key -eq $Name) {
            return [System.Net.WebUtility]::UrlDecode($pair.Substring($at + 1))
        }
    }
    return ""
}

function Send-Json {
    param([System.Net.Sockets.NetworkStream]$Stream, [int]$Status, [string]$Body)
    $reason = switch ($Status) {
        200 { "OK" }
        400 { "Bad Request" }
        401 { "Unauthorized" }
        404 { "Not Found" }
        502 { "Bad Gateway" }
        default { "Error" }
    }
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($Body)
    $header = "HTTP/1.1 $Status $reason`r`nContent-Type: application/json; charset=utf-8`r`nContent-Length: $($bytes.Length)`r`nCache-Control: no-store`r`nConnection: close`r`n`r`n"
    $headerBytes = [System.Text.Encoding]::ASCII.GetBytes($header)
    $Stream.Write($headerBytes, 0, $headerBytes.Length)
    $Stream.Write($bytes, 0, $bytes.Length)
    $Stream.Flush()
}

function Read-RequestLine {
    param([System.IO.Stream]$Stream)
    $reader = New-Object System.IO.StreamReader($Stream, [System.Text.Encoding]::ASCII, $false, 1024, $true)
    try {
        $line = $reader.ReadLine()
        while ($null -ne ($header = $reader.ReadLine()) -and $header.Length -gt 0) {}
        return $line
    } finally {
        $reader.Dispose()
    }
}

function Handle-Request {
    param([System.Net.Sockets.TcpClient]$Client)
    $stream = $Client.GetStream()
    try {
        $line = Read-RequestLine $stream
        if ($line -notmatch '^GET\s+(\S+)\s+HTTP/1\.[01]$') {
            Send-Json $stream 400 '{"error":"Only GET is supported."}'
            return
        }
        $target = $Matches[1]
        $uri = [Uri]::new(("http://127.0.0.1:{0}{1}" -f $BridgePort, $target))
        if ($uri.AbsolutePath -eq "/catalog/search/tracks") {
            $query = Get-QueryValue $uri.Query "q"
            $remote = "$Conductor/catalog/search/tracks?q=$([Uri]::EscapeDataString($query))&limit=8"
            $catalog = Invoke-RestMethod -Uri $remote -UserAgent $UserAgent -TimeoutSec 15
            $tracks = @($catalog.tracks | Where-Object { $_.playable -ne $false -and ($_.trackId -or $_.id) -and $_.title } | ForEach-Object {
                $id = if ($_.trackId) { $_.trackId } else { $_.id }
                $artists = if ($_.artistNames) { @($_.artistNames) -join ", " } else { "" }
                [pscustomobject]@{
                    id = [string]$id
                    title = [string]$_.title
                    artist = [string]$artists
                    album = [string]$_.albumTitle
                    duration = $_.duration
                }
            })
            $body = @{ tracks = $tracks } | ConvertTo-Json -Depth 8 -Compress
            Send-Json $stream 200 $body
            return
        }
        if ($uri.AbsolutePath.StartsWith("/v2/play/", [StringComparison]::Ordinal)) {
            if ([DateTimeOffset]::UtcNow.ToUnixTimeSeconds() -ge $script:SessionExpires) {
                Send-Json $stream 401 '{"error":"The Conductor session expired. Restart the bridge and complete the challenge again."}'
                return
            }
            $encodedId = $uri.AbsolutePath.Substring("/v2/play/".Length)
            if ([string]::IsNullOrWhiteSpace($encodedId) -or $encodedId.Contains("/")) {
                Send-Json $stream 400 '{"error":"Invalid Monochrome track ID."}'
                return
            }
            $id = [System.Net.WebUtility]::UrlDecode($encodedId)
            $remote = "$Conductor/v2/play/$([Uri]::EscapeDataString($id))?q=lossless&s=$([Uri]::EscapeDataString($script:Session))"
            $result = Invoke-WebRequest -Uri $remote -UseBasicParsing -UserAgent $UserAgent -TimeoutSec 15
            Send-Json $stream 200 $result.Content
            return
        }
        Send-Json $stream 404 '{"error":"Unknown Monochrome bridge endpoint."}'
    } catch {
        $body = @{ error = "The local Monochrome bridge couldn't reach Conductor."; detail = $_.Exception.Message } | ConvertTo-Json -Compress
        try { Send-Json $stream 502 $body } catch {}
    } finally {
        $stream.Dispose()
        $Client.Dispose()
    }
}

try {
    Write-Host "Starting the Monochrome session flow..."
    New-ConductorSession
    $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, $BridgePort)
    $listener.Start()
    Write-Host "Bridge ready on 127.0.0.1:$BridgePort. Keep this PowerShell window open while using Monochrome in Mochy."
    Write-Host "The session expires after about one hour. Press Ctrl+C to stop the bridge."
    while ($true) {
        $client = $listener.AcceptTcpClient()
        Handle-Request $client
    }
} catch {
    Write-Error $_.Exception.Message
} finally {
    if ($listener) { $listener.Stop() }
    $script:Session = $null
}
