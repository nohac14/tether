# Personal Windows test executable

The [ADR 0006](../adr/0006-windows-personal-test-build.md) artifact is
`artifacts/Tether-Windows-Test/Tether.exe`. The x64 MSVC release build uses
the pinned Rust and Node toolchains, `--locked`, and the `windows-test`
feature. The executable was copied to an empty directory and verified its
embedded phone interface. Its import table contains Windows system DLLs.
The app uses the installed Windows 11 Edge WebView2 Runtime.

The assembled desktop window loaded in WebView2. Its real, local IPC
returned the network-selection state, rejected a malformed start revision,
refreshed the Windows inventory, and accepted stop while idle. One eligible
private interface was available. The app used an owner-protected LocalAppData
`Tether` directory after separating storage from the framework-managed
browser profile. The published copy opened with its normal WebView2 profile,
created no TCP listener on launch, and closed normally.

Headless Edge on Windows exercised the built mobile page and a loopback Rust
host with protected storage. QR approval, cookie authentication, WebSocket
control, heartbeat, reload reconnect, two touchpad taps delivered to a mock
backend, and neutral input after disconnect passed. The final 300-test Rust
run and the 209 browser tests passed. An earlier Rust run left one record in
the test for rollback of unpublished pairing. The failure did not recur in
25 isolated runs, 12 runs of the concurrent agent-core test group, or the
final workspace run. The cause of that one failure is unresolved. The
Windows-target license, source, ban, and advisory checks passed with the
reviewed dependency notices.

The owner runs the first private-LAN pairing and actual mouse and keyboard
test with a phone. Firewall admission, real Windows input and release,
session-lock and suspend behavior, and `.local` discovery await physical or
isolated native validation. This artifact is unsigned.

## Windows excluded-port follow-up

The owner's first attempt reached private-network selection and failed on
Start. On this host, Windows excluded TCP ports 54236–54335. No application
was listening on 54321. An exclusive bind on the selected Ethernet address
returned Winsock `10013` for 54321. Bind-only checks succeeded for 55001,
57181, and 59631. These probes opened no listeners and changed no network
settings.

The rebuilt window offers those ports for explicit selection. It saves the
selected port and uses it for binding and the QR code. A denied bind shows
guidance to choose another port. A standalone WebView2 smoke test replayed
Start on the reserved port and verified the new guidance, return to network
selection, and absence of a pairing offer. The 302-test Rust workspace run,
strict Clippy, frontend lint, and documentation checks passed. The first
phone retry on this PC should select 55001.

## Start after private firewall approval

The owner selected Ethernet port 55001 and allowed Tether on private
networks. The listener could bind, but the control actor rejected an
earlier timestamp during generation activation and shut down. Recovery now
uses the control inbox's monotonic clock. Repeated supervisor faults keep
the first failure message in the window.

The published executable completed two consecutive starts on the owner's
approved private Ethernet interface at port 55001. Both starts displayed
the pairing QR and returned the embedded phone page over HTTP from the PC
using that Ethernet address. Both stops cleared the QR, closed the listener,
and returned to network selection. The probes used the existing private-only
firewall approval and sent no input. The 303-test Rust suite, including the
control-clock regression, and strict Clippy passed. Physical phone access,
pairing and actual mouse and keyboard control still need testing.

## iPhone Home Screen follow-up

After successful Safari pairing, the owner reported that opening Tether
from its standalone Home Screen icon after closing the Safari tab showed
the connection retry error. During follow-up the desktop was listening
on 55001 and returned the phone page to a request from the PC. That check
does not establish that the Home Screen app can access the listener or
use the existing credential. Compare a fresh Safari tab and the Home
Screen icon at the same address with the listener still running.

iOS can create a Home Screen bookmark by turning off **Open as Web App**.
This opens the page in the browser and provides a workaround if a fresh
Safari tab still controls the PC. Standalone behavior remains unresolved.
[WebKit's Home Screen behavior](https://webkit.org/blog/17333/webkit-features-in-safari-26-0/)

## Pairing renewal

The pairing deadline now rolls forward after authenticated use. The
304-test Windows suite covered renewing a version 1 record, restarting
with the renewed deadline, and rejecting expired credentials. The local
Edge fixture shortened its browser cookie, reconnected over WebSocket,
and verified that the successful upgrade restored the longer expiration.
It used mock input. Renewal in the iPhone Home Screen app has yet to be
verified.

## Movement and scroll latency

The owner reported delayed pointer movement and scrolling on the live
Windows build. The reactor read one input mailbox entry per periodic
16 ms sleep. At higher browser sample rates, serialized WebSocket
admission could leave frames waiting behind that timer.

Accepted control work now wakes the reactor. A periodic timeout still
drives housekeeping and safety when no work arrives. The Windows
workspace tests passed. A browser loopback test used the notified wait
path and confirmed pointer and scroll gestures reached the mock
dispatcher. Perceived latency on the physical phone still needs testing.

## Expanded phone touch surface

The phone layout removes the bottom row of click and modifier buttons.
The touchpad and vertical scroll strip fill the freed height, and the
horizontal strip reaches the usable bottom edge. Browser checks covered
portrait, landscape, both scroll-strip sides, the neutral corner, and
viewport resizing. Tap, drag, scroll, and keyboard checks passed.

On 2026-11-22, browser checks verified that the touchpad and both strips
dim on press in light and dark themes, and that the vertical arrow is
the same text glyph as the horizontal arrow rotated 90 degrees.

## Windows tray and startup on 2026-11-25

On Windows, the packaged executable opened hidden with the sign-in argument.
A tray click revealed the window, closing it hid it, and a second launch
restored the same process. The native popup contained Quit Tether and
dispatching that menu action exited with code zero. The WebView2 check
also queried the startup checkbox through local IPC. An actual Windows
sign-out/sign-in and physical phone control while hidden remain untested.

The published executable also served the mobile page over the selected
private Ethernet port 55001 while its window was hidden. Unit tests exercised
enable, query, repeated disable, and protection of a different executable's
entry in a disposable Windows registry subtree.

## Paired tab across Windows host restart

The owner reported repeated enrollments on a second PC, with the prior device
still listed after restart and the same Safari tab open. On Windows, a headless
Edge tab paired with a loopback host using a mock input backend. The host
exited and reopened its protected store in a fresh process on the same port
after a 12-second outage. The tab regained control automatically. Reloading
and reopening a previously scanned QR in a fresh document both reused the
credential. The restarted host failed the test if any new approval appeared.
A second-PC reboot with the revised build and physical Safari remains untested.

## Reconnect button and saved URL

Headless Edge on Windows kept the phone page open across the same
loopback host-process restart. The page showed Reconnect and waited after
the host came back. A click reused the original pairing. Closing the tab
and opening the saved URL in a new tab in the same profile also reused
the pairing. The host rejected any new enrollment in these checks.
The iOS Home Screen bookmark and standalone web app still need device tests.

## Automatic listening on launch

The owner reported **Ready to connect** on the PC after quitting Tether
from the tray and reopening it. In the opt-in build, the Windows host was
run in separate processes with a temporary protected settings store and
the approved private Ethernet endpoint. With automatic listening saved
and zero phones, a relaunch stayed idle. After one HTTP pairing was
approved, the next process opened the same address and port without a
Start command, served the phone page, and authenticated a WebSocket
upgrade with the original cookie. The probe sent no input commands.

The packaged desktop showed the checkbox off by default and passed
the tray launch, close and quit checks. The Windows workspace suite
passed with the pre-existing opt-in native test ignored. Physical iPhone
and Windows sign-in checks on the second PC remain open.

## Phone page blocked by Windows Firewall

The owner reported that the same URL loaded on the Windows PC while
Safari kept spinning. Windows showed an enabled inbound TCP block for
the running executable on both Private and Public profiles. The PC's
firewall was updated with a Private TCP rule limited to this executable,
the selected Ethernet interface, its local address and port 55001, and
on-subnet peers. The TCP block remains enabled on Public networks and
the UDP block remains enabled. The resulting rules were read back.
The listener was idle after the administrator prompt. The owner then
confirmed that the phone connection worked.

## Network interruption recovery

After the owner reported that Preview 4 sometimes returned to **Ready to
connect** during use, the Windows host was changed to retry automatic
listening after eligible network failures. A supervisor regression
removed the network evidence, verified that the old transport lost
authority, and restored the evidence before reopening a fresh generation.
The Windows tests also checked the retry spacing and deadline. The
specific trigger on the owner's PC remains unconfirmed.

## Windows Wi-Fi detection

On 2026-12-22 the owner reported an empty network list on a Wi-Fi PC.
The affected PC was unavailable for diagnosis. On the development PC the
read-only IP Helper scan returned 59 rows including 36 filter modules.
Wi-Fi was disconnected. The updated provider retained 23 interfaces, four
usable addresses, one private proposal and a stable revision across scans.
It did not change Windows settings.

Synthetic tests placed a private Wi-Fi adapter after 80 filter modules,
then assigned a conflicting address to a filter and checked that binding
failed. A 512-row table retained all 64 real adapters at the end. A 65th
non-filter adapter or inconsistent index failed the scan. The desktop
tests covered private, public, unverified, link-local-only and mixed
connections and removal of outdated choices.

Headless Edge 159.0.4402.72 exercised the actual desktop UI with simulated
IPC. It checked blocked profile guidance, the settings command, Refresh,
manual start after switching to Private, clearing a stale selection on
return to Public, and recovery from a failed scan. This did not change a
real Windows network profile.

An older mobile layout probe expected Disconnected before the page's
initial connection attempt. The updated probe waited for the five-second
deadline, verified Reconnect and simulated page suspension to check
Disconnected. At 320 CSS pixels the extra button pushed the right strip
about 50 pixels off-screen. With the header wrapping, both strip sides,
the neutral corner and the gutter passed in Edge at 320×568, 390×844,
780×375 and 768×1024. Resizing and preference reload also passed.

The unsigned x64 executable verified its embedded phone bundle. With no
paired devices, WebView2 showed one eligible network, reflected the saved
opt-in, rejected a malformed revision and stayed idle. Refresh, tray
reopen, second launch and Quit passed. The workspace passed 315 Rust
tests, 219 Vitest tests and four scanner tests. The opt-in fixture writer
stayed ignored. No native input, real phone, signed installer, Windows
Settings launch or physical Wi-Fi profile switch was tested.

For Preview 6 hardware checks, connect only Wi-Fi on a trusted home LAN. Check that
a Public profile gives guidance without Start. Use **Open network settings**
to check **Properties** for that connection. Only on a trusted network,
select Private and return to Tether. Verify that **Refresh** offers Wi-Fi
with its current address, that listening requires approval, and that the
phone can load the QR address and pair. Stop control and check that the
listener closes. This physical test remains open.

## Preview 7 temporary network trust

On 2026-12-22 the Windows x64 build passed 318 Rust tests, 219 frontend
tests and four scanner tests. The opt-in fixture writer stayed ignored.
Synthetic Windows tables covered Public Wi-Fi, a duplicate default route,
missing evidence, a profile change, and a different router at the same IP.
Temporary approvals failed settings projection. The supervisor invalidated
the connection, requested release and stayed stopped after evidence returned.

Headless Edge 159 exercised the desktop UI with simulated IPC. A Public
choice showed the interception warning and sent the temporary command with
the displayed revision, adapter index and port. Switching from a saved
Private choice cleared and hid automatic listening. Active status, Stop,
the minimum window width and loss of eligibility passed. The mobile layout
checks passed on both strip sides at the four sizes above.

The unsigned Windows GUI executable verified its mobile bundle. On the
development PC with Private Ethernet and no paired devices, WebView2
showed the saved preference. The temporary command rejected the Private
adapter without opening a listener. Refresh, tray launch, reopen, second
launch and Quit passed. No Windows profile or firewall rule was changed.

Physical test still needed on a trusted home Wi-Fi network Windows labels
Public. Confirm the warning, choose **Trust for this session**, and check
phone pairing with the existing firewall policy. Change networks and check
that control stops and requires fresh confirmation on return. Repeat after
Stop, lock, sleep and restart. Check that saved Private preferences survive.
Physical phone, active Wi-Fi, native injection and signed packaging remain
untested for this preview.

## Preview 8 firewall setup

On 2026-12-23 the Windows x64 workspace passed 321 Rust tests, 219
frontend tests and four scanner tests. The opt-in fixture writer remained
ignored. Nine cases in [the firewall harness](../../tooling/test-windows-firewall.ps1)
ran the embedded operation using Windows PowerShell with stubbed network
and firewall cmdlets. Real process and event handles exercised approval,
temporary cleanup, conflict detection, port repair and restoration, failed
startup, managed policy, failed readback and cleanup failure. A separate
unelevated shell launch with the same mocks reached the ready event and
completed the Private handshake.

Read-only Windows queries recognized a local, Windows-generated Tether
Public TCP block in both active and persistent stores. The Private adapter
and address checks passed. The packaged executable verified its embedded
mobile page, displayed the new setup action in WebView2 and refused
malformed requests and unsolicited repairs while idle. Tray, second launch,
reopen and Quit passed. Edge 159 with simulated IPC covered both profiles,
cancel, repair and invalidating the offer on a port change. The mobile
layout checks passed at all four previous sizes.

No live UAC approval, firewall writes, real phone, Wi-Fi-only PC, native
input or signed installation was tested. To qualify on a disposable
Windows 11 PC, compare firewall policy before and after both cancellation
and consent. Check the executable, TCP port, adapter, profile, local
address and subnet. Confirm phone pairing on a trusted LAN and verify an
unrelated app and other profiles receive no change. Test Private reuse,
Public Stop, host exit, failed bind, lock, network switch and router loss.
Check that a previous prompt block requires separate repair consent and
that Public cleanup restores the original block. Exercise managed policy,
alternate admin credentials and interrupted cleanup separately.
