const invoke = window.__TAURI__.core.invoke;
const byId = (id) => document.getElementById(id);
const status = byId("status");
const select = byId("network");
const port = byId("port");
const setup = byId("setup");
const pair = byId("pair");
const start = byId("start");
const trust = byId("trust");
const allow = byId("allow");
const autoListen = byId("auto-listen");
const autoListenHelp = byId("auto-listen-help");
const qr = byId("qr");
const notice = byId("notice");
const devices = byId("devices");
const pairState = byId("pair-state");
let state;
let pendingRequests = "";
let displayedCode;
let busy = false;
let autoListenKey;

const phaseLabels = {
  startup: "Starting",
  choose: "Ready to connect",
  starting: "Starting control",
  listening: "Listening on your private network",
  stopping: "Stopping control",
  unavailable: "Control unavailable",
};

function report(message) {
  notice.hidden = !message;
  notice.textContent = message ?? "";
}

async function command(name, args) {
  if (busy && name !== "stop_control") return;
  busy = true;
  try {
    await invoke(name, args);
    report(state?.notice);
  } catch {
    report(
      name === "open_network_settings"
        ? "Open Settings → Network & internet in Windows."
        : "Tether could not complete that request. Try again.",
    );
  } finally {
    busy = false;
  }
}

const networkReasons = {
  public: "Public profile. Tether could not verify this network for temporary trust.",
  unverified: "Windows could not confirm a Private profile. Check the connection’s properties.",
  noAddress: "No usable IP address yet. Reconnect to the network and click Refresh.",
};

function updateNetworks({ networks, blockedNetworks, revision }) {
  const options = networks.map(({ index, label, address, sessionOnly }) => {
    const option = document.createElement("option");
    option.value = String(index);
    option.textContent = label + " · " + address + (sessionOnly ? " · Public" : "");
    return option;
  });
  select.replaceChildren(...options);
  const available = options.length > 0;
  byId("network-options").hidden = !available;
  byId("network-help").hidden = available && !blockedNetworks.length;
  byId("network-empty").textContent =
    revision === "0"
      ? "Checking Windows network connections…"
      : "Connect to Wi-Fi or Ethernet, then click Refresh.";
  byId("blocked-networks").replaceChildren(
    ...blockedNetworks.map(({ label, reason }) => {
      const row = document.createElement("li");
      const name = document.createElement("strong");
      name.textContent = label;
      row.append(name, networkReasons[reason]);
      return row;
    }),
  );
  byId("profile-help").hidden = !blockedNetworks.some(({ reason }) => reason === "public");
  const settings = byId("network-settings");
  settings.hidden = available && !blockedNetworks.length;
  settings.classList.toggle("secondary", available);
}

function updateSelection(view) {
  const network = view.networks.find(({ index }) => String(index) === select.value);
  const temporary = network?.sessionOnly === true;
  start.disabled = start.hidden = !network || temporary;
  trust.disabled = trust.hidden = !temporary;
  byId("session-warning").hidden = !temporary;
  byId("automatic").hidden = temporary;
  const available = !temporary && network?.autoListenAvailable === true;
  const key = view.revision + "/" + select.value + "/" + available;
  if (key !== autoListenKey) {
    autoListen.checked = available && network?.autoListenSaved === true;
    autoListenKey = key;
  }
  autoListen.disabled = !available;
  autoListenHelp.textContent = available
    ? "Applies after you start the listener and pair a phone."
    : "Automatic listening needs a verified private IPv4 network. You can still start it manually.";
  byId("firewall-help").hidden = allow.hidden = allow.disabled = !network || !!view.configuring;
  if (network && !view.configuring) {
    const repair = matchesRepair(view);
    const action = repair ? "repair the Tether block" : "allow network access";
    allow.textContent = temporary
      ? "Trust for this session and " + action
      : repair
        ? "Repair the Tether block"
        : "Allow network access";
    byId("firewall-help").textContent =
      (repair ? "Windows blocked Tether. Repair makes an exception for this TCP port. " : "") +
      "Approve Windows PowerShell to add a firewall rule for this adapter, port and subnet, then start Tether. " +
      (temporary
        ? "The rule lasts one session."
        : "Windows saves the Private rule for this PC address.");
  }
}

function matchesRepair(view) {
  return (
    view.repair?.index === Number(select.value) &&
    view.repair.port === Number(port.value) &&
    view.repair.autoListen === autoListen.checked
  );
}

function showCode(data) {
  if (data?.bits === displayedCode) return;
  displayedCode = data?.bits;
  qr.hidden = true;
  const context = qr.getContext("2d");
  if (!context) return;
  if (
    !data ||
    !Number.isInteger(data.width) ||
    data.width < 21 ||
    data.width > 177 ||
    data.bits.length !== data.width * data.width
  ) {
    context.clearRect(0, 0, qr.width, qr.height);
    return;
  }
  const module = 5;
  const quiet = 4;
  const size = (data.width + 2 * quiet) * module;
  qr.width = size;
  qr.height = size;
  context.fillStyle = "#fff";
  context.fillRect(0, 0, size, size);
  context.fillStyle = "#000";
  for (let row = 0; row < data.width; row += 1) {
    for (let column = 0; column < data.width; column += 1) {
      if (data.bits[row * data.width + column] === "1") {
        context.fillRect((quiet + column) * module, (quiet + row) * module, module, module);
      }
    }
  }
  qr.hidden = false;
}

function updateApprovals(view) {
  const keys = view.generation + "/" + view.pending.map(({ id }) => id).join(",");
  if (keys === pendingRequests) return;
  pendingRequests = keys;
  devices.replaceChildren(
    ...view.pending.map(({ id, label }) => {
      const row = document.createElement("li");
      const name = document.createElement("span");
      name.textContent = label;
      row.append(name);
      for (const approve of [true, false]) {
        const button = document.createElement("button");
        button.type = "button";
        button.textContent = approve ? "Approve" : "Deny";
        if (!approve) button.className = "secondary";
        button.addEventListener("click", () => {
          void command("decide_phone", { generation: view.generation, request: id, approve });
        });
        row.append(button);
      }
      return row;
    }),
  );
}

function display(view) {
  status.textContent = view.controlling ? "Phone in control" : phaseLabels[view.phase];
  if (view.sessionOnly && view.phase === "listening" && !view.controlling) {
    status.textContent = "Listening for this session";
  }
  byId("session-active").hidden = !view.sessionOnly;
  if (view.phase === "choose" && !view.networks.length) {
    status.textContent =
      view.revision === "0" && !view.notice ? "Checking networks" : "Setup needed";
  }
  if (view.configuring) status.textContent = "Checking firewall access";
  byId("firewall-progress").hidden = !view.configuring;
  setup.hidden = view.phase !== "choose" || !!view.configuring;
  pair.hidden = view.phase !== "listening";
  byId("phone-address").hidden = !view.listeningAddress;
  byId("listener-url").textContent = view.listeningAddress ?? "";
  byId("approvals").hidden = !view.pending.length;
  byId("paired").hidden = view.paired === 0;
  byId("paired-count").textContent =
    view.paired + (view.paired === 1 ? " paired phone" : " paired phones");
  if (state?.revision !== view.revision || state?.phase !== view.phase) updateNetworks(view);
  byId("network-empty").hidden =
    view.networks.length > 0 ||
    view.blockedNetworks.length > 0 ||
    (view.revision === "0" && !!view.notice);
  if (state?.port !== view.port) {
    port.replaceChildren(
      ...Array.from(new Set([...view.ports, view.port]), (number) => {
        const option = document.createElement("option");
        option.value = String(number);
        option.textContent = option.value;
        return option;
      }),
    );
    port.value = String(view.port);
  }
  updateSelection(view);
  if (view.notice !== state?.notice || view.revision !== state?.revision) {
    report(view.notice);
  }
  pairState.textContent = view.qr
    ? ""
    : view.connected
      ? view.connected + " connected. Generate a new code to pair another phone."
      : "Generate a new code to pair a phone.";
  showCode(view.qr);
  updateApprovals(view);
  state = view;
}

start.addEventListener("click", () => {
  if (state && !start.disabled && select.value !== "" && port.value !== "") {
    void command("start_network", {
      revision: state.revision,
      index: Number(select.value),
      port: Number(port.value),
      autoListen: autoListen.checked && !autoListen.disabled,
    });
  }
});
trust.addEventListener("click", () => {
  if (state && !trust.disabled && select.value !== "" && port.value !== "") {
    void command("trust_network_for_session", {
      revision: state.revision,
      index: Number(select.value),
      port: Number(port.value),
    });
  }
});
allow.addEventListener("click", () => {
  if (!state || allow.disabled || state.phase !== "choose" || state.configuring) return;
  const network = state.networks.find(({ index }) => String(index) === select.value);
  if (!network || !port.value) return;
  void command("configure_firewall", {
    revision: state.revision,
    index: network.index,
    port: Number(port.value),
    mode: network.sessionOnly ? "trustForSession" : autoListen.checked ? "automatic" : "private",
    repair: matchesRepair(state),
  });
});
byId("cancel-setup").addEventListener("click", () => void command("stop_control"));
for (const element of [select, port, autoListen]) {
  element.addEventListener("change", () => {
    if (state) updateSelection(state);
  });
}
byId("refresh").addEventListener("click", () => {
  void command("refresh_networks");
});
byId("network-settings").addEventListener("click", () => {
  void command("open_network_settings");
});
byId("stop").addEventListener("click", () => {
  void command("stop_control");
});
byId("offer").addEventListener("click", () => {
  void command("new_code");
});
byId("forget").addEventListener("click", () => {
  if (window.confirm("Forget every paired phone and stop control?")) void command("revoke_phones");
});

async function update() {
  try {
    display(await invoke("snapshot"));
  } catch {
    report("Tether could not reach the local control service.");
  }
  window.setTimeout(() => {
    void update();
  }, 350);
}

const startup = byId("startup");
const startupNotice = byId("startup-notice");
let checkingStartup = false;
async function syncStartup(change) {
  if (checkingStartup) return;
  checkingStartup = true;
  startup.disabled = true;
  try {
    const registration = await (change
      ? invoke("set_autostart", { enabled: startup.checked })
      : invoke("get_autostart_state"));
    startup.indeterminate = false;
    startup.checked = registration.enabled;
    startupNotice.hidden = !registration.blocked;
    startupNotice.textContent =
      "Windows has disabled Tether. To run it at sign-in, enable Tether under Settings → Apps → Startup.";
  } catch (error) {
    // Show an unknown state if Windows could not confirm the registration.
    startup.checked = false;
    startup.indeterminate = true;
    startupNotice.textContent = String(error);
    startupNotice.hidden = false;
  } finally {
    startup.disabled = false;
    checkingStartup = false;
  }
}
startup.addEventListener("change", () => void syncStartup(true));
window.addEventListener("focus", () => void syncStartup(false));
void syncStartup(false);
void update();
