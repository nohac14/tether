param([int]$OwnerId, [string]$Ip, [string]$Network, [int]$Prefix,
      [int]$Adapter, [int]$Port, [string]$Profile, [int]$Repair, [string]$Nonce)

# Embedded in the executable. Only typed values from the reactor enter here.
$ErrorActionPreference = 'Stop'
$env:PSModulePath = $PSHOME + '\Modules'
$created = $false
$changed = $false
$keep = $false
$result = 23
function Confirm-Owner {
    if ($owner.HasExited -or $stop.WaitOne(0)) { throw 'Stopped' }
}
function Confirm-Network {
    Confirm-Owner
    $current = @(Get-NetConnectionProfile -InterfaceIndex $Adapter)
    $address = @(Get-NetIPAddress -InterfaceIndex $Adapter -IPAddress $Ip)
    if ($current.Count -ne 1 -or $current[0].NetworkCategory -ne $Profile -or
        $address.Count -ne 1 -or $address[0].PrefixLength -ne $Prefix -or
        $address[0].AddressState -ne 'Preferred' -or $address[0].SkipAsSource -or
        $current[0].InterfaceAlias -ne $aliasName) { throw 'Changed' }
}
function Get-TetherRule([string]$Id, [string]$Store) {
    try {
        Get-NetFirewallRule -PolicyStore $Store -Name $Id -ErrorAction Stop
    } catch {
        if ($_.FullyQualifiedErrorId -notlike 'CmdletizationQuery_NotFound_InstanceID,*') { throw }
    }
}
function Get-Blocks {
    try {
        $apps = @(Get-NetFirewallApplicationFilter -PolicyStore ActiveStore -Program $program -ErrorAction Stop)
    } catch {
        if ($_.FullyQualifiedErrorId -like 'CmdletizationQuery_NotFound_AppPath,*') { return }
        throw
    }
    if ($apps.Count -gt 128) { throw 'Too many filters' }
    foreach ($app in $apps) {
        if ($app.Program -ne $program) { throw 'Unexpected program' }
        $rule = $app | Get-NetFirewallRule
        if ($rule.Direction -ne 'Inbound' -or $rule.Action -ne 'Block' -or $rule.Enabled -ne 'True') { continue }
        if ($rule.Profile -ne 'Any' -and ([string]$rule.Profile -split ',\s*') -notcontains $Profile) { continue }
        $filter = $rule | Get-NetFirewallPortFilter
        if ([string]$filter.Protocol -notin @('TCP','6','Any','256')) { continue }
        foreach ($range in $filter.LocalPort) {
            if ($range -match '^(\d+)(?:-(\d+))?$') {
                $last = if ($Matches[2]) { [int]$Matches[2] } else { [int]$Matches[1] }
                if ($Port -lt [int]$Matches[1] -or $Port -gt $last) { continue }
            }
            $rule
            break
        }
    }
}
function Test-GeneratedBlock($Rule) {
    if ($Rule.PolicyStoreSourceType -ne 'Local' -or $Rule.Profile -ne $Profile -or
        $Rule.Name -notmatch ('^TCP Query User\{[a-f0-9-]{36}\}' + [regex]::Escape($program) + '$') -or
        $Rule.Direction -ne 'Inbound' -or $Rule.Action -ne 'Block' -or $Rule.Enabled -ne 'True') { return $false }
    $ports = $Rule | Get-NetFirewallPortFilter
    $addresses = $Rule | Get-NetFirewallAddressFilter
    return (($Rule | Get-NetFirewallApplicationFilter).Program -eq $program -and
        $ports.Protocol -eq 'TCP' -and [string]$ports.RemotePort -eq 'Any' -and
        [string]$addresses.LocalAddress -eq 'Any' -and [string]$addresses.RemoteAddress -eq 'Any' -and
        [string]($Rule | Get-NetFirewallInterfaceFilter).InterfaceAlias -eq 'Any')
}
function Test-Allow($Rule) {
    if (!$Rule -or $Rule.Name -ne $name -or $Rule.PolicyStoreSourceType -ne 'Local' -or
        $Rule.Direction -ne 'Inbound' -or $Rule.Action -ne 'Allow' -or $Rule.Enabled -ne 'True' -or
        $Rule.Profile -ne $Profile -or $Rule.PrimaryStatus -ne 'OK') { return $false }
    $ports = $Rule | Get-NetFirewallPortFilter
    $addresses = $Rule | Get-NetFirewallAddressFilter
    $remote = [string]$addresses.RemoteAddress
    if ($remote -ne $cidr -and $remote -match '^([^/]+)/(\d+\.\d+\.\d+\.\d+)$') {
        $mask = [System.Net.IPAddress]::Parse($Matches[2]).GetAddressBytes()
        $expected = ([uint64]4294967295 -shl (32 - $Prefix)) -band [uint64]4294967295
        [array]::Reverse($mask)
        if ([BitConverter]::ToUInt32($mask,0) -eq $expected) { $remote = $Matches[1] + '/' + $Prefix }
    }
    return (($Rule | Get-NetFirewallApplicationFilter).Program -eq $program -and
        $ports.Protocol -eq 'TCP' -and [string]$ports.LocalPort -eq [string]$Port -and
        [string]$addresses.LocalAddress -eq $Ip -and $remote -eq $cidr -and
        [string]($Rule | Get-NetFirewallInterfaceFilter).InterfaceAlias -eq $aliasName)
}
try {
    if ($Profile -notin @('Private','Public') -or $Port -lt 1024 -or $Port -gt 65535 -or
        $Nonce -notmatch '^[0-9a-f]{32}$' -or $Prefix -lt 1 -or $Adapter -lt 1) { throw 'Invalid selection' }
    $base = 'Local\TetherFirewall-' + $Nonce
    $stop = [Threading.EventWaitHandle]::OpenExisting($base + '-stop')
    $ready = [Threading.EventWaitHandle]::OpenExisting($base + '-ready')
    $commit = [Threading.EventWaitHandle]::OpenExisting($base + '-commit')
    $owner = [Diagnostics.Process]::GetProcessById($OwnerId)
    $null = $owner.Handle
    Confirm-Owner
    $program = $owner.MainModule.FileName
    if ($program -notmatch '^[a-z]:\\.+\.exe$' -or $program -match '[\[\]*?%]') { throw 'Invalid program' }
    $aliasName = (Get-NetIPAddress -InterfaceIndex $Adapter -IPAddress $Ip).InterfaceAlias
    if (!$aliasName -or $aliasName -match '[\[\]*?]') { throw 'Invalid adapter' }
    Confirm-Network
    $policy = Get-NetFirewallProfile -PolicyStore ActiveStore -Name $Profile
    if (!$policy -or [string]$policy.Enabled -ne 'True' -or [string]$policy.AllowInboundRules -eq 'False' -or
        [string]$policy.AllowLocalFirewallRules -eq 'False') { exit 22 }
    $blocks = @(Get-Blocks)
    if ($blocks.Count -gt 0) {
        if ($blocks.Count -ne 1 -or !(Test-GeneratedBlock $blocks[0])) { exit 22 }
        $blockId = $blocks[0].Name
        $block = Get-TetherRule $blockId 'PersistentStore'
        if (!(Test-GeneratedBlock $block) -or [string]($block | Get-NetFirewallPortFilter).LocalPort -ne 'Any') { exit 22 }
        if ($Repair -ne 1) { exit 21 }
        $remaining = @('1-' + ($Port - 1))
        if ($Port -lt 65535) { $remaining += [string]($Port + 1) + '-65535' }
    }
    $cidr = $Network + '/' + $Prefix
    $name = 'Tether.LAN.Public.' + $Nonce
    if ($Profile -eq 'Private') {
        $scope = $program + '|' + $aliasName + '|' + $Ip + '|' + $cidr + '|' + $Port
        $hash = [Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::UTF8.GetBytes($scope))
        $name = 'Tether.LAN.Private.' + [BitConverter]::ToString($hash).Replace('-','')
    }
    $existing = Get-TetherRule $name 'PersistentStore'
    Confirm-Network
    if (!$existing) {
        $null = New-NetFirewallRule -Name $name -DisplayName ('Tether LAN TCP ' + $Port + ' (' + $Profile + ')') -PolicyStore PersistentStore -Enabled True -Direction Inbound -Action Allow -Protocol TCP -Program $program -Profile $Profile -InterfaceAlias $aliasName -LocalAddress $Ip -LocalPort $Port -RemoteAddress $cidr -EdgeTraversalPolicy Block
        $created = $true
    } elseif ($Profile -ne 'Private' -or !(Test-Allow $existing)) { throw 'Conflict' }
    if (!(Test-Allow (Get-TetherRule $name 'ActiveStore'))) { throw 'Rule not active' }
    if ($blockId) {
        Confirm-Owner
        $block = Get-TetherRule $blockId 'PersistentStore'
        if (!(Test-GeneratedBlock $block) -or [string]($block | Get-NetFirewallPortFilter).LocalPort -ne 'Any') { throw 'Changed' }
        Set-NetFirewallRule -InputObject $block -Protocol TCP -LocalPort $remaining
        $changed = $true
        if (@(Get-Blocks).Count) { throw 'Still blocked' }
    }
    Confirm-Network
    $null = $ready.Set()
    $binding = [Diagnostics.Stopwatch]::StartNew()
    while (!$commit.WaitOne(100)) {
        Confirm-Owner
        if ($binding.Elapsed.TotalSeconds -gt 12) { throw 'Start failed' }
    }
    Confirm-Owner
    if ($Profile -eq 'Private') {
        $keep = $true
    } else {
        $timer = [Diagnostics.Stopwatch]::StartNew()
        while (!$stop.WaitOne(250) -and !$owner.HasExited -and $timer.Elapsed.TotalHours -lt 24) {}
    }
    $result = 0
} catch {
    $result = 23
} finally {
    if (!$keep -and $changed) {
        try {
            $current = Get-TetherRule $blockId 'PersistentStore'
            if (!(Test-GeneratedBlock $current) -or
                [string]($current | Get-NetFirewallPortFilter).LocalPort -ne [string]$remaining) { throw 'Changed' }
            Set-NetFirewallRule -InputObject $current -Protocol TCP -LocalPort Any
        } catch { $result = 24 }
    }
    if (!$keep -and $created) {
        try {
            Remove-NetFirewallRule -PolicyStore PersistentStore -Name $name
            if (Get-TetherRule $name 'PersistentStore') { throw 'Cleanup' }
        } catch { $result = 24 }
    }
}
exit $result
