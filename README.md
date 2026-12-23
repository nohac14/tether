# Tether

A LAN-only remote mouse and keyboard application.

The desktop application hosts a local mobile web interface. A phone or
tablet on the same LAN connects through its browser and controls the
computer's mouse and keyboard.

Target desktop platforms:

- Windows
- macOS
- Linux

Windows 11 x64 is the first delivery target. See the
[validation matrix](docs/operations/support-matrix.md) for current evidence and
the [Windows setup guide](docs/manual-tests/test-environment-setup.md#windows-11-x86-64-setup)
for build prerequisites.

## Personal Windows test

Run `artifacts/Tether-Windows-Test/Tether.exe` on the Windows 11 x64 PC you
want to control. This unsigned build uses the PC's installed Edge WebView2
Runtime. It opens a local window and waits for you to select a network.

1. Connect the PC and phone to the same trusted home network. The PC can use
   Wi-Fi or Ethernet. Avoid public hotspots, hotels and guest networks.
   Traffic is unencrypted. An attacker could read typed text or take control.
2. Select your network and port. For firewall setup, choose **Allow network
   access**. On a trusted home LAN marked Public, read the warning and
   choose **Trust for this session and allow network access**. Approve the
   Windows PowerShell administrator prompt that follows your click. Tether
   starts listening after setup. If Windows previously blocked Tether,
   review the repair offer and approve a second prompt to accept it.
3. Scan the QR code with your phone and approve the phone in the Tether
   window. Try the touchpad and keyboard in a normal Windows app.
4. Click **Stop control** to disconnect. Closing the window keeps Tether running.
   To exit, right-click the Tether icon in the Windows system tray and choose
   **Quit Tether**.

If access already works, use **Start on this network** or **Trust for this
session** to skip firewall setup. Temporary trust needs one Public network
profile and a verified IPv4 gateway. Check your router and click **Refresh**
if it is unavailable. The Windows network profile stays unchanged.

Setup allows inbound TCP for this executable, adapter, PC address, port and
subnet. Windows keeps the Private rule. Run setup again if these change.
Public access ends on Stop, a detected network change, lock, sleep, exit
or after 24 hours with the helper. Closing to the tray keeps it active.
Keep Windows Firewall enabled. Managed restrictions or Wi-Fi client
isolation can still prevent connections. After a power loss or forced
helper shutdown, check Windows Firewall for leftover Tether rules.

To start the listener automatically when opening Tether, select your Private
network, check **Listen automatically on this network when Tether opens**,
and click **Start on this network**. Future launches can listen when an
existing pairing is valid and Windows can verify the same network and PC
address. If the network or address changes, select the network manually.
If the saved network returns after a brief interruption, the app can
resume listening and you can tap **Reconnect** on the phone.
To also open Tether in the tray when you sign in to Windows, check **Start
Tether in the tray when I sign in**.

You can keep a paired phone's page on the iPhone Home Screen.
On iOS 26, turn off **Open as Web App** when adding the page if you want
the shortcut to open in your default browser. Use the same browser profile
you paired with.
Reopen that page after starting Tether on the same address and port. The PC
window shows the full phone address whenever it is listening. A fresh page tries once.
Tap **Reconnect** if the PC took longer to start or you return to a paused
page. Scanning a pairing QR in a browser that still
has its valid credential also reconnects the existing phone. Pairing
expires after 30 days without an authenticated connection. A changed PC IP or
cleared browser data can require pairing again.

To rebuild it with the pinned Windows toolchain from Visual Studio Developer
PowerShell, run the following command. The executable is under Cargo's release
output for the selected target.

```powershell
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo build --locked --target x86_64-pc-windows-msvc --release -p tether-desktop --features windows-test
```

## Project status

The architecture review is accepted and reconciled into `SPEC.md`. The manual
environment inventory and verified repository/toolchain skeleton are complete.
The platform-neutral input domain, normalization, mock backend, bounded
fail-safe dispatcher, settings/installation-identity storage, canonical key
mapping, and inert backend conformance suite are implemented. Native backends,
sessions, networking, and user interfaces proceed through the
dependency-ordered plan.

- [Architecture and feasibility review](docs/architecture-review.md)
- [Accepted architecture decisions](docs/architecture-decisions.md)
- [Open risks and validation gates](docs/open-risks.md)
- [Repository structure](docs/repository-structure.md)
- [Component documentation plan](docs/documentation-plan.md)
- [Dependency-ordered implementation plan](docs/implementation-plan.md)
- [Dependency and supply-chain policy](docs/dependency-policy.md)
- [Initial dependency and license inventory](docs/dependency-inventory.md)
- [Agent development instructions](AGENTS.md)
