const invoke = (cmd, args) => {
  if (!window.__TAURI__) {
    return Promise.resolve({ ok: false, error: "Tauri bridge not available" });
  }
  return window.__TAURI__.core.invoke(cmd, args || {});
};

let latest = null;
let panel = "overview";
let dialogKey = "";
let devicesKey = "";
const unpairArmed = new Set();

function $(id) { return document.getElementById(id); }

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function kv(label, value, mono) {
  const row = el("div", "kv");
  row.append(el("span", "", label), el("strong", mono ? "mono" : "", String(value)));
  return row;
}

function showPanel(name) {
  panel = name;
  document.querySelectorAll(".panel").forEach((node) => {
    node.hidden = node.id !== `panel-${name}`;
  });
  document.querySelectorAll(".nav-item").forEach((node) => {
    const active = node.dataset.panel === name;
    node.classList.toggle("is-active", active);
    if (active) node.setAttribute("aria-current", "page");
    else node.removeAttribute("aria-current");
  });
  $("page-title").textContent = name.charAt(0).toUpperCase() + name.slice(1);
}

document.querySelectorAll(".nav-item").forEach((node) => {
  node.addEventListener("click", () => showPanel(node.dataset.panel));
});

async function run(cmd) {
  const reply = await invoke("control", { cmd });
  if (!reply.ok) console.warn("control failed", cmd, reply.error);
  await refresh();
  return reply;
}

$("pair-button").addEventListener("click", () => run("pair.start"));
$("open-pairing").addEventListener("click", () => run("pair.start"));
$("disconnect-button").addEventListener("click", () => run("disconnect"));

function setQrSvg(container, svgText) {
  container.replaceChildren();
  const parsed = new DOMParser().parseFromString(svgText, "image/svg+xml");
  const root = parsed.documentElement;
  if (root && root.nodeName.toLowerCase() === "svg") {
    container.appendChild(document.importNode(root, true));
  }
}

function openPairDialog(status) {
  const pairing = status.pairing;
  const dialog = $("pair-dialog");
  const body = $("dialog-body");
  const actions = $("dialog-actions");
  if (!pairing) {
    if (dialog.open) dialog.close();
    dialogKey = "";
    return;
  }
  if (pairing.open) {
    const key = "open:" + pairing.code;
    if (dialogKey === key && dialog.open) {
      const secs = pairing.expires_in_s || 0;
      const exp = $("dialog-expires");
      if (exp) exp.textContent = `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")}`;
      const bar = $("dialog-bar");
      if (bar) bar.style.width = `${Math.min(100, (secs / 300) * 100)}%`;
      return;
    }
    dialogKey = key;
    actions.replaceChildren();
    $("dialog-title").textContent = "Pair a phone";
    const seconds = pairing.expires_in_s || 0;
    body.replaceChildren();
    body.append(
      el("p", "muted", "Scan this QR code with Pipit Remote, or enter the code and fingerprint by hand."),
    );
    const qr = el("div", "qr");
    qr.id = "pair-qr";
    qr.setAttribute("aria-label", "Pairing QR code");
    body.appendChild(qr);
    body.appendChild(el("div", "code", pairing.code));
    const bar = el("div", "bar");
    const fill = el("span");
    fill.id = "dialog-bar";
    fill.style.width = `${Math.min(100, (seconds / 300) * 100)}%`;
    bar.appendChild(fill);
    body.appendChild(bar);
    body.appendChild(kv("Fingerprint", pairing.fingerprint_prefix, true));
    body.appendChild(kv("Host", `${pairing.host}:${pairing.port}`, true));
    const expires = kv("Expires in", `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`);
    expires.lastChild.id = "dialog-expires";
    body.appendChild(expires);
    const cancel = el("button", "secondary", "Cancel pairing");
    cancel.type = "button";
    cancel.onclick = () => run("pair.cancel");
    actions.appendChild(cancel);
    invoke("pair_qr").then((reply) => {
      const container = $("pair-qr");
      if (container && reply && reply.ok) setQrSvg(container, reply.svg);
    });
  } else if (pairing.request) {
    const key = "request:" + pairing.device_name;
    if (dialogKey === key && dialog.open) return;
    dialogKey = key;
    actions.replaceChildren();
    $("dialog-title").textContent = "Pairing request";
    body.replaceChildren();
    const line = el("p");
    line.append(
      el("strong", "", pairing.device_name),
      document.createTextNode(" wants to pair with this desktop."),
    );
    body.appendChild(line);
    const deny = el("button", "secondary", "Deny");
    deny.type = "button";
    deny.onclick = () => run("pair.deny");
    const allow = el("button", "primary", "Allow this phone");
    allow.type = "button";
    allow.onclick = () => run("pair.allow");
    actions.append(deny, allow);
  }
  if (!dialog.open) dialog.showModal();
}

function renderDevices(devices) {
  const key = devices.map((device) => `${device.device_id_prefix}:${device.device_name}`).join("|");
  if (key === devicesKey) return;
  devicesKey = key;
  unpairArmed.clear();
  const list = $("devices-list");
  list.replaceChildren();
  if (devices.length === 0) {
    list.appendChild(el("p", "muted", "No phone paired yet."));
    return;
  }
  for (const device of devices) {
    const row = el("div", "device-row");
    const info = el("div");
    info.append(
      el("div", "", device.device_name),
      el("div", "mono muted", device.device_id_prefix),
    );
    const unpair = el("button", "danger", "Unpair");
    unpair.type = "button";
    unpair.onclick = async () => {
      if (!unpairArmed.has(device.device_id_prefix)) {
        unpairArmed.add(device.device_id_prefix);
        unpair.textContent = "Confirm unpair";
        setTimeout(() => {
          if (unpairArmed.delete(device.device_id_prefix)) unpair.textContent = "Unpair";
        }, 3000);
        return;
      }
      unpairArmed.delete(device.device_id_prefix);
      await invoke("unpair_device", { prefix: device.device_id_prefix });
      devicesKey = "";
      await refresh();
    };
    row.append(info, unpair);
    list.appendChild(row);
  }
}

function render(status) {
  latest = status;
  const online = status.ok === true;
  const state = online ? status.state : "offline";
  $("agent-state-text").textContent = online ? state : "Agent offline";
  const dot = document.querySelector("#agent-state .dot");
  dot.className = "dot " + (!online ? "offline" : state === "active" ? "online" : state === "pairing" ? "busy" : "online");
  if (!online) {
    $("hero-title").textContent = "Agent is offline.";
    $("hero-copy").textContent = "Start pipitd.service on this desktop.";
    openPairDialog(null);
    return;
  }
  const devices = status.devices || [];
  const session = status.session;
  $("stat-network").textContent = status.network_path || "—";
  $("stat-listen").textContent = status.listen || "—";
  $("stat-devices").textContent = String(devices.length);
  $("stat-session").textContent = session ? "Active" : "Idle";
  $("fingerprint").textContent = status.fingerprint_prefix || "—";

  const heroActions = $("hero-actions");
  heroActions.replaceChildren();
  if (session) {
    $("hero-title").textContent = `${session.device_name} is connected.`;
    $("hero-copy").textContent = `${session.fps} fps · ${(session.bitrate_kbps / 1000).toFixed(1)} Mbps`;
    const open = el("button", "secondary", "Open session");
    open.type = "button";
    open.onclick = () => showPanel("session");
    const disconnect = el("button", "danger", "Disconnect phone");
    disconnect.type = "button";
    disconnect.onclick = () => run("disconnect");
    heroActions.append(open, disconnect);
  } else if (devices.length > 0) {
    $("hero-title").textContent = `${devices[0].device_name} is paired.`;
    $("hero-copy").textContent = "Open Pipit Remote on the phone to connect.";
    const pair = el("button", "secondary", "Pair another phone");
    pair.type = "button";
    pair.onclick = () => run("pair.start");
    heroActions.append(pair);
  } else {
    $("hero-title").textContent = "Your desktop is ready for your phone.";
    $("hero-copy").textContent = "Pair once. Connect over Tailscale.";
    const pair = el("button", "primary", "Pair a phone");
    pair.type = "button";
    pair.onclick = () => run("pair.start");
    heroActions.append(pair);
  }

  const pairingInfo = $("pairing-info");
  if (status.pairing && status.pairing.open) {
    pairingInfo.textContent = `Pairing open. Code ${status.pairing.code}. Expires in ${status.pairing.expires_in_s} s.`;
  } else if (status.pairing && status.pairing.request) {
    pairingInfo.textContent = `${status.pairing.device_name} wants to pair.`;
  } else {
    pairingInfo.textContent = "No pairing window is open.";
  }

  renderDevices(devices);

  $("session-empty").hidden = Boolean(session);
  $("session-live").hidden = !session;
  if (session) {
    $("session-device").textContent = session.device_name;
    $("session-fps").textContent = `${session.fps} fps`;
    $("session-bitrate").textContent = `${(session.bitrate_kbps / 1000).toFixed(1)} Mbps`;
    $("session-duration").textContent = `${session.duration_s} s`;
  }
  const settings = $("settings-info");
  settings.replaceChildren(
    kv("Network path", status.network_path),
    kv("Listen", status.listen),
    kv("Certificate prefix", status.fingerprint_prefix),
    kv("Config file", "~/.config/pipit/config.toml"),
  );

  openPairDialog(status);
}

async function refresh() {
  const status = await invoke("status");
  render(status || { ok: false, error: "no reply" });
}

refresh();
setInterval(refresh, 500);
