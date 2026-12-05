"use strict";

// Hop's management window. Rust pushes state with hop.render(state) and
// one-off events with hop.event(e); the page sends commands back over IPC.

(() => {
  const boot = window.__HOP__ || {};
  const $ = (id) => document.getElementById(id);
  const send = (cmd, extra = {}) => window.ipc.postMessage(JSON.stringify({ cmd, ...extra }));
  const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);

  if (boot.mica) document.body.classList.add("mica");
  const setAccent = (hex) => hex && document.documentElement.style.setProperty("--accent-base", hex);
  setAccent(boot.accent);

  // Release builds behave like an app, not a web page.
  if (!boot.dev) {
    document.addEventListener("contextmenu", (e) => e.preventDefault());
    document.addEventListener("keydown", (e) => {
      if ((e.ctrlKey && ["r", "p", "f", "g", "j", "u"].includes(e.key.toLowerCase())) || e.key === "F5") e.preventDefault();
    });
  }

  let state = null;
  const IDLE_CHOICES = [0, 5, 10, 30, 60];

  // ---- sheets ------------------------------------------------------------

  let openSheet = null;
  const sheets = ["pairing", "firewall", "settings", "forget"];

  function showSheet(name) {
    if (openSheet === name) return;
    closeMenus();
    for (const s of sheets) $(`sheet-${s}`).hidden = s !== name;
    $("smoke").hidden = !name;
    openSheet = name;
    if (name === "pairing") resetPairingView();
    if (name) {
      const footer = $(`sheet-${name}`).querySelector(".sheet-footer");
      (footer.querySelector(".button.accent:not([hidden])") || footer.querySelector(".button:not([hidden])"))?.focus({ focusVisible: false });
    }
  }

  function closeSheet() {
    const was = openSheet;
    showSheet(null);
    if (was === "pairing" && state?.pairing && !pairingDone) send("cancelPairing");
    if (was === "firewall") send("firewallLater");
  }

  $("smoke").addEventListener("click", () => { if (openSheet !== "firewall") closeSheet(); });
  document.addEventListener("keydown", (e) => {
    if (e.key !== "Escape") return;
    if (document.querySelector(".menu:not([hidden])")) return closeMenus();
    if (openSheet) closeSheet();
    else send("hide");
  });

  // ---- menus -------------------------------------------------------------

  function closeMenus() {
    for (const m of document.querySelectorAll(".menu")) m.hidden = true;
  }

  function toggleMenu(menu, items, onPick) {
    const opening = menu.hidden;
    closeMenus();
    if (!opening) return;
    menu.innerHTML = "";
    for (const item of items) {
      const b = document.createElement("button");
      b.textContent = item.label;
      if (item.selected) b.classList.add("selected");
      b.addEventListener("click", (e) => {
        e.stopPropagation();
        closeMenus();
        onPick(item.value);
      });
      menu.appendChild(b);
    }
    menu.hidden = false;
  }

  document.addEventListener("click", (e) => {
    if (!e.target.closest(".device-picker, .select")) closeMenus();
  });

  // ---- hero --------------------------------------------------------------

  function renderHero(s) {
    const d = s.device;
    const art = $("heroArt");
    const status = $("status");
    const name = $("deviceName");
    const primary = $("primary");
    const multiple = s.devices.length > 1;

    name.innerHTML = esc(d ? d.name : "No headphones") + (multiple ? ' <span class="glyph">&#xE70D;</span>' : "");
    name.classList.toggle("has-menu", multiple);

    let text, cls;
    if (!d) {
      text = "Pair your AirPods with this PC in Bluetooth settings";
      cls = "";
    } else if (s.busy === "claim") {
      text = "Connecting…";
      cls = "busy";
    } else if (s.busy === "release") {
      text = "Releasing to your iPhone…";
      cls = "busy";
    } else if (d.connected) {
      text = s.pcPlaying ? "Connected to this PC · Playing" : "Connected to this PC";
      cls = "on";
    } else {
      text = "On another device";
      cls = "";
    }
    $("statusText").textContent = text;
    status.className = `status ${cls}`;
    art.classList.toggle("away", !d || (!d.connected && !s.busy));
    art.classList.toggle("busy", !!s.busy);

    if (!d) {
      primary.textContent = "Open Bluetooth settings";
      primary.dataset.action = "bluetooth";
      primary.disabled = false;
    } else {
      primary.textContent = d.connected ? "Release to iPhone" : "Connect to this PC";
      primary.dataset.action = d.connected ? "release" : "connect";
      primary.disabled = !!s.busy;
    }
  }

  $("primary").addEventListener("click", () => {
    const action = $("primary").dataset.action;
    if (action === "bluetooth") return send("open", { target: "bluetooth" });
    send(action, { id: state?.device?.id });
  });

  $("deviceName").addEventListener("click", (e) => {
    e.stopPropagation();
    if (!state || state.devices.length < 2) return;
    toggleMenu(
      $("deviceMenu"),
      state.devices.map((d) => ({ label: d.name, value: d.id, selected: d.id === state.device?.id })),
      (id) => send("select", { id }),
    );
  });

  // ---- phones ------------------------------------------------------------

  function ago(seconds) {
    const diff = Math.max(0, Date.now() / 1000 - seconds);
    if (diff < 60) return "just now";
    if (diff < 3600) return `${Math.round(diff / 60)} min ago`;
    if (diff < 86400) return `${Math.round(diff / 3600)} h ago`;
    const days = Math.round(diff / 86400);
    return days === 1 ? "yesterday" : `${days} days ago`;
  }

  let forgetId = null;

  function renderPhones(s) {
    const list = $("phones");
    if (!s.phones.length) {
      list.innerHTML = `
        <div class="empty">
          <span class="glyph">&#xE8EA;</span>
          <div class="row-text">
            <div class="row-title">No iPhone paired yet</div>
            <div class="row-sub">Open Hop on your iPhone and choose ${esc(s.pcName)}, or pair from here.</div>
          </div>
          <button class="button accent" data-pair>Pair</button>
        </div>`;
      list.querySelector("[data-pair]").addEventListener("click", () => send("pair"));
      return;
    }
    list.innerHTML = s.phones
      .map(
        (p) => `
        <div class="row">
          <span class="phone-icon ${p.online ? "online" : ""}"><span class="glyph">&#xE8EA;</span></span>
          <div class="row-text">
            <div class="row-title">${esc(p.name)}</div>
            <div class="row-sub">${p.online ? "Connected now" : `Paired ${ago(p.pairedAt)}`}</div>
          </div>
          <button class="icon-button" title="Forget" aria-label="Forget ${esc(p.name)}" data-forget="${esc(p.id)}"><span class="glyph">&#xE74D;</span></button>
        </div>`,
      )
      .join("");
    for (const b of list.querySelectorAll("[data-forget]")) {
      b.addEventListener("click", () => {
        forgetId = b.dataset.forget;
        const phone = state.phones.find((p) => p.id === forgetId);
        $("forgetTitle").textContent = `Forget ${phone ? phone.name : "this iPhone"}?`;
        showSheet("forget");
      });
    }
  }

  $("pairButton").addEventListener("click", () => send("pair"));
  $("forgetCancel").addEventListener("click", closeSheet);
  $("forgetConfirm").addEventListener("click", () => {
    if (forgetId) send("forget", { id: forgetId });
    forgetId = null;
    closeSheet();
  });

  // ---- rules -------------------------------------------------------------

  function sendRules(patch) {
    if (!state) return;
    state.rules = { ...state.rules, ...patch };
    send("rules", { rules: state.rules });
  }

  function renderRules(s) {
    $("autoClaim").checked = s.rules.autoClaim;
    $("makeDefault").checked = s.rules.makeDefault;
    $("idleLabel").textContent = s.rules.autoRelease ? `After ${s.rules.idleMinutes} min` : "Never";
  }

  $("autoClaim").addEventListener("change", (e) => sendRules({ autoClaim: e.target.checked }));
  $("makeDefault").addEventListener("change", (e) => sendRules({ makeDefault: e.target.checked }));
  $("idleButton").addEventListener("click", (e) => {
    e.stopPropagation();
    const r = state.rules;
    toggleMenu(
      $("idleMenu"),
      IDLE_CHOICES.map((m) => ({
        label: m ? `After ${m} minutes` : "Never",
        value: m,
        selected: m ? r.autoRelease && r.idleMinutes === m : !r.autoRelease,
      })),
      (m) => sendRules(m ? { autoRelease: true, idleMinutes: m } : { autoRelease: false }),
    );
  });

  // ---- alerts ------------------------------------------------------------

  function renderAlerts(s) {
    const alerts = [];
    if (s.firewall === "blocked") {
      alerts.push({
        icon: "&#xEA18;",
        title: "Your iPhone can't connect",
        body: "Windows Firewall is blocking Hop on this network.",
        action: "Allow Hop",
        run: () => send("fixFirewall"),
      });
    }
    if (s.publicNetwork) {
      alerts.push({
        icon: "&#xE968;",
        title: "This network is set to Public",
        body: "Windows hides this PC from other devices on public networks. Set it to Private so your iPhone can find it.",
        action: "Open network settings",
        run: () => send("open", { target: "network" }),
      });
    }
    if (s.listening === false && s.firewall !== "blocked") {
      alerts.push({ icon: "&#xE7BA;", title: "Hop isn't listening", body: "Your iPhone can't reach this PC until Hop starts its connection. Restart Hop." });
    }
    const box = $("alerts");
    box.innerHTML = alerts
      .map(
        (a, i) => `
        <div class="alert">
          <span class="glyph">${a.icon}</span>
          <div class="alert-text">
            <div class="alert-title">${esc(a.title)}</div>
            <div class="alert-body">${esc(a.body)}</div>
            ${a.action ? `<button class="button" data-alert="${i}">${esc(a.action)}</button>` : ""}
          </div>
        </div>`,
      )
      .join("");
    for (const b of box.querySelectorAll("[data-alert]")) b.addEventListener("click", () => alerts[+b.dataset.alert].run());
  }

  // ---- pairing -----------------------------------------------------------

  let pairingDone = false;
  let deadline = 0;
  let totalSeconds = 180;
  let lastCode = null;

  function resetPairingView() {
    pairingDone = false;
    $("pairBody").hidden = false;
    $("pairSuccess").hidden = true;
    $("pairClose").textContent = "Cancel";
    $("pairClose").classList.remove("accent");
    $("pairNew").hidden = true;
  }

  function renderPairing(s) {
    const p = s.pairing;
    if (pairingDone) return;
    const code = $("code");
    if (p) {
      if (p.code !== lastCode) {
        lastCode = p.code;
        totalSeconds = Math.max(p.secondsLeft, 1);
        code.innerHTML = p.code
          .split("")
          .map((d, i) => `${i === 3 ? '<span class="gap"></span>' : ""}<span class="digit" style="animation-delay:${i * 40}ms">${d}</span>`)
          .join("");
      }
      deadline = Date.now() + p.secondsLeft * 1000;
      code.classList.remove("expired");
      $("pairNew").hidden = true;
      const who = p.phoneName ? `On ${esc(p.phoneName)}` : "On your iPhone";
      $("pairText").innerHTML = `${who}, open Hop, choose <b>${esc(s.pcName)}</b>, and enter this code.`;
    } else if (openSheet === "pairing" && lastCode) {
      // The code expired or was withdrawn while the sheet was open.
      code.classList.add("expired");
      deadline = 0;
      $("pairNew").hidden = false;
    }
    tick();
  }

  function tick() {
    const left = Math.max(0, deadline - Date.now());
    $("countdownBar").style.transform = `scaleX(${Math.min(1, left / (totalSeconds * 1000))})`;
    const secs = Math.ceil(left / 1000);
    $("countdownLabel").textContent = left > 0 ? `Expires in ${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")}` : "This code expired";
  }
  setInterval(() => openSheet === "pairing" && !pairingDone && tick(), 250);

  $("pairClose").addEventListener("click", closeSheet);
  $("pairNew").addEventListener("click", () => {
    lastCode = null;
    send("pair");
  });

  function onPaired(name) {
    pairingDone = true;
    lastCode = null;
    if (openSheet !== "pairing") showSheet("pairing"), (pairingDone = true);
    $("pairBody").hidden = true;
    $("pairSuccess").hidden = false;
    $("pairedTitle").textContent = `${name} is paired`;
    $("pairClose").textContent = "Done";
    $("pairClose").classList.add("accent");
    $("pairNew").hidden = true;
    setTimeout(() => openSheet === "pairing" && pairingDone && showSheet(null), 3200);
  }

  // ---- settings ----------------------------------------------------------

  $("openSettings").addEventListener("click", () => showSheet("settings"));
  $("settingsDone").addEventListener("click", closeSheet);
  $("quit").addEventListener("click", () => send("quit"));
  $("autostart").addEventListener("change", (e) => send("autostart", { on: e.target.checked }));
  for (const b of document.querySelectorAll("[data-open]")) b.addEventListener("click", () => send("open", { target: b.dataset.open }));

  function renderSettings(s) {
    $("autostart").checked = s.autostart;
    $("dataDir").textContent = s.dataDir;
    const mode = { installed: "Installed", portable: "Portable", loose: "Not installed" }[s.mode] || s.mode;
    $("about").innerHTML = `Hop ${esc(s.version)} · ${esc(mode)}<br>${esc(s.location)}`;
  }

  // ---- firewall ----------------------------------------------------------

  $("fwAllow").addEventListener("click", () => {
    $("fwError").hidden = true;
    $("fwAllow").disabled = true;
    send("fixFirewall");
  });
  $("fwLater").addEventListener("click", closeSheet);

  // ---- toast -------------------------------------------------------------

  let toastTimer = null;
  function toast(title, text, icon = "&#xE73E;") {
    const t = $("toast");
    $("toastTitle").textContent = title;
    $("toastText").textContent = text || "";
    $("toastIcon").innerHTML = icon;
    t.classList.remove("leaving");
    t.hidden = false;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      t.classList.add("leaving");
      setTimeout(() => (t.hidden = true), 260);
    }, 4200);
  }

  // ---- footer ------------------------------------------------------------

  function renderFooter(s) {
    const where = s.address ? `Listening on ${esc(s.address)}` : s.listening ? "Listening" : "Not listening";
    $("footer").innerHTML = `${esc(s.pcName)} · ${where}`;
  }

  // ---- entry points ------------------------------------------------------

  window.hop = {
    render(s) {
      state = s;
      renderAlerts(s);
      renderHero(s);
      renderPhones(s);
      renderRules(s);
      renderPairing(s);
      renderSettings(s);
      renderFooter(s);
      // Opening on its own only happens for a code; close it if the code is gone and nothing's showing.
    },
    event(e) {
      switch (e.type) {
        case "open":
          if (e.sheet === "pairing") lastCode = null, resetPairingView();
          showSheet(e.sheet);
          if (state) window.hop.render(state);
          break;
        case "paired":
          onPaired(e.name);
          break;
        case "toast":
          toast(e.title, e.text);
          break;
        case "firewallFixed":
          $("fwAllow").disabled = false;
          if (openSheet === "firewall") showSheet(null);
          break;
        case "firewallFailed":
          $("fwAllow").disabled = false;
          $("fwError").textContent = e.text || "Windows didn't allow the change.";
          $("fwError").hidden = false;
          break;
        case "accent":
          setAccent(e.accent);
          break;
      }
    },
  };

  send("ready");
})();
