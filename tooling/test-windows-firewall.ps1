# No elevation or policy writes. Exercise the embedded operation with real
# Windows process/events and stub every network and firewall cmdlet.
$ErrorActionPreference = 'Stop'
$source = Get-Content (Join-Path $PSScriptRoot '../crates/agent-core/src/windows_test/firewall.ps1') -Raw
$fixture = @'
$ErrorActionPreference='Stop'
$PSModuleAutoLoadingPreference='None'
$global:allowRule = $null
$global:blockPorts = 'Any'
function Get-NetConnectionProfile {
    @{NetworkCategory=$Profile; InterfaceAlias='Wi-Fi'}
}
function Get-NetIPAddress {
    @{InterfaceAlias='Wi-Fi'; PrefixLength=24; AddressState='Preferred'; SkipAsSource=$false}
}
function Get-NetFirewallProfile {
    @{Enabled='True'; AllowInboundRules='True'; AllowLocalFirewallRules=($case -ne 'policy')}
}
function Get-NetFirewallApplicationFilter {
    if ($input.MoveNext() -or $case -in @('blocked','repair','managed','rollback')) { @{Program=$program} }
}
function Get-NetFirewallRule {
    param($Name,$PolicyStore)
    if ($Name -like 'Tether.LAN.*') {return $global:allowRule}
    $origin = if ($case -eq 'managed') {'GroupPolicy'} else {'Local'}
    @{Direction='Inbound'; Action='Block'; Enabled='True'; Profile=$Profile; PolicyStoreSourceType=$origin;
        Name=('TCP Query User{64b8abde-47f4-41a0-a63e-4f715fbf0b30}'+$program)}
}
function Get-NetFirewallPortFilter {
    foreach ($item in $input) {
        $local = if ($item.Action -eq 'Allow') {'54321'} else {$global:blockPorts}
        @{Protocol='TCP';LocalPort=$local;RemotePort='Any'}
    }
}
function Get-NetFirewallAddressFilter {
    foreach ($item in $input) {
        if ($item.Action -eq 'Allow') {
            @{LocalAddress='192.0.2.42';RemoteAddress='192.0.2.0/255.255.255.0'}
        } else { @{LocalAddress='Any';RemoteAddress='Any'} }
    }
}
function Get-NetFirewallInterfaceFilter {
    foreach ($item in $input) {
        if ($item.Action -eq 'Allow') { @{InterfaceAlias='Wi-Fi'} } else { @{InterfaceAlias='Any'} }
    }
}
function New-NetFirewallRule {
    param($Name,$DisplayName,$PolicyStore,$Enabled,$Direction,$Action,$Protocol,$Program,
          $Profile,$InterfaceAlias,$LocalAddress,$LocalPort,$RemoteAddress,$EdgeTraversalPolicy)
    if ($Program -ne $owner.MainModule.FileName -or $Protocol -ne 'TCP' -or $InterfaceAlias -ne 'Wi-Fi' -or
        $LocalPort -ne 54321 -or $LocalAddress -ne '192.0.2.42' -or $RemoteAddress -ne '192.0.2.0/24' -or
        $EdgeTraversalPolicy -ne 'Block' -or $Name -notlike ('Tether.LAN.'+$Profile+'.*')) { exit 90 }
    [Console]::WriteLine('add')
    $status = if ($case -eq 'inactive') {'Error'} else {'OK'}
    $global:allowRule=@{Name=$Name;Direction=$Direction;Action=$Action;Enabled=$Enabled;Profile=$Profile;
        PolicyStoreSourceType='Local'; PrimaryStatus=$status}
}
function Set-NetFirewallRule {
    param($InputObject,$Protocol,$LocalPort)
    if ($InputObject.Action -ne 'Block' -or $Protocol -ne 'TCP') { exit 91 }
    [Console]::WriteLine('ports '+[string]$LocalPort)
    $global:blockPorts=$LocalPort
}
function Remove-NetFirewallRule {
    param($PolicyStore,$Name)
    if ($Name -ne $global:allowRule.Name) { exit 92 }
    [Console]::WriteLine('remove')
    if ($case -eq 'cleanup') { throw 'Removal failed' }
    $global:allowRule=$null
}
'@
function Test-FirewallOperation($CaseName,$ProfileName,$RepairFlag,$Expected,$Trace) {
    $nonce=[guid]::NewGuid().ToString('N')
    $base='Local\TetherFirewall-'+$nonce
    $stop=[Threading.EventWaitHandle]::new($false,'ManualReset',$base+'-stop')
    $ready=[Threading.EventWaitHandle]::new($false,'ManualReset',$base+'-ready')
    $commit=[Threading.EventWaitHandle]::new($false,'ManualReset',$base+'-commit')
    try {
        $script = $fixture + [Environment]::NewLine + '$case=''' + $CaseName + '''' + [Environment]::NewLine +
            '& { ' + $source + " } $PID '192.0.2.42' '192.0.2.0' 24 7 54321 '$ProfileName' $RepairFlag '$nonce'"
        if ($script.Contains('"')) { throw 'Unexpected quoting' }
        $info=[Diagnostics.ProcessStartInfo]::new()
        $info.FileName=[Environment]::SystemDirectory+'\WindowsPowerShell\v1.0\powershell.exe'
        $info.Arguments='-NoLogo -NoProfile -NonInteractive -Command "'+$script+'"'
        $info.CreateNoWindow=$true
        $info.UseShellExecute=$false
        $info.RedirectStandardOutput=$true
        $child=[Diagnostics.Process]::Start($info)
        $timer=[Diagnostics.Stopwatch]::StartNew()
        while (!$child.HasExited -and !$ready.WaitOne(50) -and $timer.Elapsed.TotalSeconds -lt 12) {}
        if ($ready.WaitOne(0)) {
            if ($CaseName -ne 'rollback') { $null=$commit.Set() }
            if ($ProfileName -eq 'Public') {
                Start-Sleep -Milliseconds 250
                $null=$stop.Set()
            }
        }
        if (!$child.WaitForExit(5000)) { throw "Timeout in $CaseName" }
        $actual=$child.StandardOutput.ReadToEnd().Trim() -replace '\r?\n',','
        if ($child.ExitCode -ne $Expected -or $actual -ne $Trace) {
            throw "$CaseName returned $($child.ExitCode) with '$actual', expected $Expected with '$Trace'"
        }
        Write-Output "Passed $CaseName"
    } finally {
        $stop.Dispose()
        $ready.Dispose()
        $commit.Dispose()
    }
}
Test-FirewallOperation 'private' Private 0 0 'add'
Test-FirewallOperation 'public' Public 0 0 'add,remove'
Test-FirewallOperation 'blocked' Public 0 21 ''
Test-FirewallOperation 'repair' Public 1 0 'add,ports 1-54320 54322-65535,ports Any,remove'
Test-FirewallOperation 'rollback' Public 1 23 'add,ports 1-54320 54322-65535,ports Any,remove'
Test-FirewallOperation 'managed' Public 1 22 ''
Test-FirewallOperation 'policy' Private 1 22 ''
Test-FirewallOperation 'inactive' Private 0 23 'add,remove'
Test-FirewallOperation 'cleanup' Public 0 24 'add,remove'
