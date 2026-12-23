# ADR 0009 — Optional Windows firewall setup

The owner approved the firewall-only exception on 2026-12-23. This amends
C-04 and ADR 0008 for the Windows preview. D-01 through D-05 still apply.

Run the host, UI and input pipeline at normal integrity. Only a local,
foreground setup action can request UAC for a fixed operation using system
Windows PowerShell and NetSecurity. Embed its source in the binary. Never
load a writable script, accept free-form arguments, bypass execution policy
or elevate Tether. Recheck the interface and address before writing and
repeat normal listener validation before admitting clients.

Apply the narrow rule in SPEC §17.4. Explicit blocks win over allow rules.
Require separate local consent to repair a Windows prompt's matching TCP
block. Exclude only the selected port from that block. Respect managed rules
and refuse ambiguous repairs. Use a bounded setup deadline, cancellation
signal and process monitoring. Keep a Private rule only after the listener
starts. The Public helper owns cleanup when the grant ends or the host dies.
Forced helper termination or power loss can interrupt rollback.

See [Microsoft firewall rule precedence and policy merging](https://learn.microsoft.com/windows/security/operating-system-security/network-security/windows-firewall/rules)
and [NetSecurity rule parameters](https://learn.microsoft.com/powershell/module/netsecurity/new-netfirewallrule).
