# Local per-project Studio helper for Windows PowerShell 5.1+.
# A session ends with stop or process exit. No OS startup or service changes.
[CmdletBinding()]
param(
    [Parameter(Position=0)][ValidateSet('start','status','stop','call')][string]$Action='status',
    [Parameter(Position=1)][string]$Method='system.status',
    [Parameter(Position=2)][string]$Json='{}',
    [string]$RequestFile,
    [string]$Project='AegisLab',
    [string]$HomeDir,
    [ValidateRange(1,3600)][int]$TimeoutSeconds=600
)
$ErrorActionPreference='Stop'
$utf8=[Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding=$utf8
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) { throw 'Use Studio --serve on this platform' }
# Call DPAPI directly. A caller such as Python or another PowerShell version
# can supply a PSModulePath incompatible with the inbox security cmdlets.
if (-not ('System.Security.Cryptography.ProtectedData' -as [type])) {
    Add-Type -AssemblyName System.Security
}
$scope=[Security.Cryptography.DataProtectionScope]::CurrentUser
if ($Project -notmatch '^[a-zA-Z][a-zA-Z0-9._-]{0,79}$' -or $Project.Contains('..') -or $Project.EndsWith('.')) { throw 'Invalid project name' }
if (!$HomeDir) { $HomeDir=$PSScriptRoot }
$homePath=(Get-Item -LiteralPath $HomeDir).FullName
$studio=(Get-Item -LiteralPath (Join-Path $homePath 'OreoStudio.exe')).FullName
$mod=Join-Path (Join-Path $homePath 'Mods') $Project
$dir=Join-Path (Join-Path $homePath 'StudioOutput') 'Sessions'
foreach($folder in @((Split-Path $dir -Parent),$dir)) {
    [IO.Directory]::CreateDirectory($folder) | Out-Null
    if ((Get-Item -LiteralPath $folder).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Refusing a linked session directory' }
}
$record=Join-Path $dir ($Project+'.local')
foreach($name in @($record,($record+'.lock'))) {
    if ((Test-Path -LiteralPath $name) -and ((Get-Item -LiteralPath $name -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Refusing a linked session file' }
}
function Read-OreoSession {
    if (!(Test-Path -LiteralPath $record -PathType Leaf)) { return }
    $cipher=[IO.File]::ReadAllBytes($record)
    $plain=[Security.Cryptography.ProtectedData]::Unprotect($cipher,$null,$scope)
    try { $info=$utf8.GetString($plain) | ConvertFrom-Json }
    finally { [Array]::Clear($plain,0,$plain.Length) }
    if ($info.host -ne '127.0.0.1' -or $info.token -notmatch '^[0-9a-f]{64}$' -or $info.project -ne $Project) {throw 'Invalid session'}
    $process=Get-Process -Id ([int]$info.pid) -ErrorAction SilentlyContinue
    if (!$process -or $process.Path -ne $studio -or $process.StartTime.ToUniversalTime().Ticks.ToString() -ne $info.born){return}
    return $info
}
function Invoke-OreoLocalRequest($Session, [string]$Operation, [string]$Payload) {
    if ($Operation -notmatch '^[a-z][a-z0-9]*(\.[a-z][A-Za-z0-9_]*)+$') { throw 'Invalid method' }
    if ($utf8.GetByteCount($Payload) -gt 16776500) {throw 'Request is too large'}
    $request='{"jsonrpc":"2.0","id":1,"token":"' + $Session.token + '","method":"' + $Operation + '","params":' + $Payload.Trim().Replace([char]13,[char]32).Replace([char]10,[char]32) + '}'
    $client=[Net.Sockets.TcpClient]::new()
    try{
        $client.SendTimeout=$TimeoutSeconds*1000
        $client.ReceiveTimeout=$TimeoutSeconds*1000
        $client.Connect([Net.IPAddress]::Loopback,[int]$Session.port)
        $stream=$client.GetStream()
        $message=$utf8.GetBytes($request+[char]10)
        $stream.Write($message,0,$message.Length)
        $reader=[IO.StreamReader]::new($stream,$utf8)
        $line=$reader.ReadLine()
        if (!$line){throw 'No Studio response'}
        return $line
    }finally{$client.Dispose()}
}
# Serialize starts and stops. Calls never retry a possibly committed write.
$clock=[Diagnostics.Stopwatch]::StartNew()
while ($true) {
    try {
        $gate=[IO.File]::Open($record+'.lock',[IO.FileMode]::OpenOrCreate,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
        break
    } catch [IO.IOException] {
        if (($_.Exception.HResult -band 65535) -notin @(32,33) -or $clock.Elapsed.TotalSeconds -gt 30){throw}
        Start-Sleep -Milliseconds 50
    }
}
try {
    $connection=Read-OreoSession
    if ($Action -eq 'start' -and !$connection) {
        if (!(Test-Path -LiteralPath (Join-Path $mod 'Plugins') -PathType Container)){throw 'Missing editable project'}
        $psi=[Diagnostics.ProcessStartInfo]::new()
        $psi.FileName=$studio
        $psi.WorkingDirectory=$homePath
        # Shell launch does not inherit the AI caller's standard streams.
        # Read the greeting on a fresh local pipe already owned by this
        # process. The authorization token never appears in the command line.
        $nonce=[Guid]::NewGuid().ToString('N')
        $psi.Arguments='--mod "Mods\'+$Project+'" --listen session-'+$nonce
        if (Test-Path -LiteralPath (Join-Path $homePath 'Oreo.exe') -PathType Leaf) {$psi.Arguments+=' --game "Oreo.exe"'}
        $psi.UseShellExecute=$true
        $psi.WindowStyle=[Diagnostics.ProcessWindowStyle]::Hidden
        $pipe=[IO.Pipes.NamedPipeServerStream]::new("OreoStudio-$nonce",[IO.Pipes.PipeDirection]::In,1,[IO.Pipes.PipeTransmissionMode]::Byte,[IO.Pipes.PipeOptions]::Asynchronous)
        $proc=$null
        try {
            $wait=$pipe.WaitForConnectionAsync()
            $proc=[Diagnostics.Process]::Start($psi)
            $elapsed=[Diagnostics.Stopwatch]::StartNew()
            while (!$wait.Wait(150)) {
                if ($proc.HasExited -or $elapsed.Elapsed.TotalSeconds -gt 30){throw 'Studio failed to open this project'}
            }
            $reader=[IO.StreamReader]::new($pipe,$utf8)
            $hello=$reader.ReadLineAsync()
            if (!$hello.Wait(5000) -or !$hello.Result){throw 'Studio did not start'}
            $connection=$hello.Result | ConvertFrom-Json
            if ($connection.pid -ne $proc.Id -or $connection.host -ne '127.0.0.1' -or $connection.project -ne $Project -or $connection.token -notmatch '^[0-9a-f]{64}$'){throw 'Invalid Studio greeting'}
            $connection | Add-Member -NotePropertyName born -NotePropertyValue $proc.StartTime.ToUniversalTime().Ticks.ToString()
            $plain=$utf8.GetBytes(($connection|ConvertTo-Json -Compress))
            try { $encrypted=[Security.Cryptography.ProtectedData]::Protect($plain,$null,$scope) }
            finally { [Array]::Clear($plain,0,$plain.Length) }
            $temp=Join-Path $dir ([Guid]::NewGuid().ToString('N')+'.new')
            [IO.File]::WriteAllBytes($temp,$encrypted)
            if (Test-Path -LiteralPath $record){
                $old=$temp+'.previous'
                [IO.File]::Replace($temp,$record,$old)
                [IO.File]::Delete($old)
            }else{[IO.File]::Move($temp,$record)}
        } catch {
            if ($proc -and !$proc.HasExited){ $proc.Kill(); $proc.WaitForExit() }
            throw
        } finally { $pipe.Dispose(); if ($proc) { $proc.Dispose() } }
    }
    if (!$connection){
        if ($Action -eq 'call'){throw 'No service for this project. Run start first.'}
        [Console]::WriteLine('{"running":false}')
        return
    }
    if ($Action -eq 'call'){
        $gate.Dispose()
        if ($RequestFile){$Json=[IO.File]::ReadAllText((Get-Item -LiteralPath $RequestFile).FullName,$utf8)}
        $reply=Invoke-OreoLocalRequest $connection $Method $Json
    }elseif($Action -eq 'stop'){
        $proc=Get-Process -Id ([int]$connection.pid) -ErrorAction Stop
        $reply=Invoke-OreoLocalRequest $connection 'system.shutdown' '{}'
        if (!$proc.WaitForExit(15000)){throw 'Waiting for the service to shut down'}
        [IO.File]::Delete($record)
    }else{
        $gate.Dispose()
        $reply=Invoke-OreoLocalRequest $connection 'system.status' '{}'
    }
    [Console]::WriteLine($reply)
    if ($reply -match '^\{"error":'){ exit 2 }
    if ($reply.Contains('"ok":false')) {
        $outcome=($reply | ConvertFrom-Json).result.ok
        if ($outcome -is [bool] -and !$outcome){exit 1}
    }
} finally { $gate.Dispose() }
