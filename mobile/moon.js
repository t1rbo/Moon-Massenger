// SPDX-License-Identifier: MPL-2.0
import { createAudio, timeline } from "./audio.js";
const ui = (id) => document.getElementById(id);
const core = window.__TAURI__?.core;
let profile;
let active;
let busy = false;
let toast;
let customFont;
let onlinePeer;
let onlineTimer;
let onlineHistory;
let refreshPending = false;
let nearbyView;
let nearbyTimer;
let nearbySending = false;
let nearbyFeed;
let nearbyRevision = 0;

const audio = createAudio({
  notify: status,
  async sendSignal({mode, peer}, text) {
    if (mode === "nearby") return core.invoke("nearby_signal", {key:peer, text});
    return core.invoke("send_text", {name:peer, text});
  },
  async transmit({mode, peer}, parts, session) {
    if (mode === "local") return send("voice", parts[0], peer);
    if (mode === "nearby") {
      renderNearby(await core.invoke("nearby_queue", {key:peer, text:parts[0]}));
      tickNearby();
      return;
    }
    session.cursor ??= 0;
    while (session.cursor < parts.length) {
      await core.invoke("send_text", {name:peer, text:parts[session.cursor]});
      session.cursor++;
    }
    refreshThread();
  }
});

function onlineTarget(name) {
  return {mode:"online", peer:name, label:"@" + name};
}

function nearbyTarget(key) {
  const contact = nearbyView?.contacts.find(c => c.invite.key === key);
  if (!contact || !nearbyView.invite) return null;
  return {mode:"nearby", peer:key, label:"@" + contact.invite.name};
}

function drawThread(feed, messages, target) {
  const rows = timeline(messages, text => audio.incoming(target, text));
  const state = JSON.stringify(rows);
  if (feed._rendered === state) return;
  feed._rendered = state;
  audio.clearPlayback();
  feed.replaceChildren(...rows.map(note => {
    const bubble = item("div", note.text, note.mine ? "bubble" : "bubble incoming");
    audio.renderNote(bubble, note);
    if (note.mine && "delivered" in note) bubble.append(item("small", note.delivered ? " · Доставлено" : " · В очереди"));
    return bubble;
  }));
  if (!rows.length) feed.append(item("p", "Сообщений пока нет", "empty"));
  feed.scrollTop = feed.scrollHeight;
}

async function pollSignals() {
  if (!nearbyView?.invite || ui("nearby").hidden || document.hidden) return;
  const revision = nearbyRevision;
  try {
    const signals = await core.invoke("nearby_signals");
    if (revision !== nearbyRevision || ui("nearby").hidden || document.hidden) return;
    for (const [key, text] of signals) {
      const target = nearbyTarget(key);
      if (target) audio.incoming(target, text);
    }
  } catch (error) { status(String(error)); }
}

function setupAudio() {
  ui("chat-voice").onclick = () => audio.record({mode:"local", peer:active, label:ui("chat-title").textContent});
  ui("online-voice").onclick = () => audio.record(onlineTarget(onlinePeer));
  ui("online-call").onclick = () => audio.call(onlineTarget(onlinePeer));
  for (const [id, method] of [["nearby-voice","record"], ["nearby-call","call"]]) {
    ui(id).onclick = () => {
      const target = nearbyTarget(ui("nearby-peers").value);
      if (target) audio[method](target);
    };
  }
  setInterval(pollSignals, 750);
}

function status(value, persistent = false) {
  clearTimeout(toast);
  ui("status").textContent = value;
  ui("status").hidden = !value;
  if (value && !persistent) toast = setTimeout(() => status(""), 4500);
}

function show(id) {
  audio.shutdown();
  for (const name of ["local-access", "chat-list", "chat", "settings", "online", "online-chat", "nearby"]) ui(name).hidden = name !== id;
  if (id !== "online-chat") clearInterval(onlineTimer);
}

function item(tag, text, className = "") {
  const node = document.createElement(tag);
  node.textContent = text;
  node.className = className;
  return node;
}

function initials(chat) {
  return chat.username === "moon_notes" ? "✦" : chat.username.slice(0, 2).toUpperCase();
}

function renderList() {
  const query = ui("search").value.trim().toLowerCase();
  ui("profile-link").textContent = "@" + profile.username;
  ui("chats").replaceChildren();
  for (const chat of profile.chats) {
    if (!`${chat.title} @${chat.username}`.toLowerCase().includes(query)) continue;
    const row = item("button", "", "chat-row");
    const details = item("div", "");
    const last = chat.messages.at(-1);
    details.append(item("b", chat.title), item("small", last?.kind === "voice" ? "Голосовое сообщение" : last?.text ?? "Сообщений пока нет"));
    row.append(item("span", initials(chat), "avatar"), details);
    row.addEventListener("click", () => enter(chat.username));
    ui("chats").append(row);
  }
  if (!ui("chats").childElementCount) ui("chats").append(item("small", "Чаты не найдены"));
}

// Only these bundled illustrations can be rendered. Messages carry a short ID.
const motionPack = new Map([
  ["🌙💤", ["Сонная Луна", "doze", `
    <path fill="#fff2b0" d="M68 19a42 42 0 1 0 33 64Q60 87 50 53Q45 31 68 19Z"/>
    <path fill="#ffc688" d="M19 53Q27 103 87 86L101 83A42 42 0 0 1 19 53"/>
    <path d="M30 62q5 7 10 0m10 4q5 7 10 0" stroke="#493250" stroke-width="3.5" stroke-linecap="round" fill="none"/>
    <ellipse cx="31" cy="72" rx="6" ry="3" fill="#ffa58e"/>
    <path class="accent" d="M68 48h10l-10 12h10m6-35h15L84 42h15" stroke="#c3bbff" fill="none" stroke-width="4" stroke-linejoin="round" stroke-linecap="round"/>`]],
  ["🪐💫", ["На орбите", "orbit", `
    <circle cx="60" cy="60" r="34" fill="#a99aff"/>
    <path fill="#786ade" d="M36 36Q27 80 78 71L94 62A34 34 0 0 1 36 36"/>
    <path d="M32 41q17 8 42-11" stroke="#dfd5ff" stroke-width="6" fill="none"/>
    <path d="M27 56C-38 117 158 44 89 41" fill="none" stroke="#ffdf99" stroke-width="6" stroke-linecap="round"/>
    <g class="accent"><circle cx="103" cy="38" r="8" fill="#fff4bf"/><circle cx="100" cy="35" r="3" fill="white"/></g>`]],
  ["💜✨", ["Пульс", "beat", `
    <path fill="#ca92ff" d="M60 101C46 91 12 67 16 43C19 22 46 17 60 37C74 17 101 22 104 43C108 67 74 91 60 101"/>
    <path fill="#9a6bfa" d="M22 64Q65 103 104 44Q108 67 60 101Q30 79 22 64"/>
    <path d="M28 46q2-10 12-11" stroke="#ffe5ff" stroke-width="7" stroke-linecap="round" fill="none"/>
    <path class="accent" fill="#fff5bc" d="M86 13l4 14 13 4-13 4-4 15-4-15-14-4 14-4Z"/>`]],
  ["🚀🌟", ["Старт", "lift", `
    <g transform="rotate(36 60 60)">
      <path class="accent" fill="#ffb05c" d="M46 74Q44 92 60 111Q76 92 74 74"/>
      <path fill="#fff3a2" d="M52 76L60 97L68 76"/>
      <path fill="#a688ff" d="M44 49Q25 58 29 90L48 76H72L91 90Q95 58 76 49"/>
      <path fill="#f5efff" d="M60 11Q33 32 45 78H75Q87 32 60 11"/>
      <path fill="#ef8da9" d="M60 11Q52 17 47 30H73Q68 17 60 11"/>
      <circle cx="60" cy="49" r="10" stroke="#6554ae" stroke-width="4" fill="#77dcff"/>
      <circle cx="57" cy="46" r="3" fill="white"/>
    </g>`]],
]);

function animatedSticker(id, replay) {
  const entry = motionPack.get(id);
  if (!entry) return null;
  const [title, motion, drawing] = entry;
  const node = item(replay ? "button" : "span", "", "motion " + motion);
  node.title = title;
  node.innerHTML = `<svg viewBox="0 0 120 120" aria-hidden="true">
    <path class="glint" fill="#fff4b5" d="M19 16l2 7 7 2-7 2-2 7-2-7-7-2 7-2Zm80 67 2 6 6 2-6 2-2 6-2-6-6-2 6-2Z"/>
    <g class="figure">${drawing}</g></svg>`;
  if (replay) {
    node.type = "button";
    node.setAttribute("aria-label", title + " · Повторить анимацию");
    node.onclick = () => {
      for (const animation of node.getAnimations({ subtree: true })) {
        animation.currentTime = 0;
        animation.play();
      }
    };
  }
  return node;
}

function renderChat() {
  audio.clearPlayback();
  const chat = profile.chats.find((entry) => entry.username === active);
  const feed = ui("messages");
  ui("chat-avatar").textContent = initials(chat);
  ui("chat-title").textContent = chat.title;
  ui("chat-handle").textContent = "@" + chat.username;
  feed.replaceChildren();
  if (!chat.messages.length) feed.append(item("p", "Здесь появятся сообщения", "empty"));
  for (const message of chat.messages) {
    const bubble = item("div", message.kind === "voice" ? "Голосовое" : message.text, "bubble");
    if (message.kind === "voice") audio.renderNote(bubble, timeline([message], () => {})[0]);
    if (message.kind === "sticker") {
      bubble.classList.add("sticker");
      const art = animatedSticker(message.text, true);
      if (art) bubble.replaceChildren(art);
    }
    if (message.attachment) {
      const bytes = new Intl.NumberFormat("ru").format(message.attachment.bytes);
      bubble.textContent = `${message.text}\n${bytes} Б`;
      if (message.kind === "gif") {
        core.invoke("gif_data", { id: message.attachment.id }).then((bytes) => {
          if (!bubble.isConnected) return;
          const gif = item("img", "");
          const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: "image/gif" }));
          gif.onload = gif.onerror = () => URL.revokeObjectURL(url);
          gif.src = url;
          gif.alt = message.text;
          gif.addEventListener("load", () => { feed.scrollTop = feed.scrollHeight; });
          bubble.replaceChildren(gif);
        }).catch(() => { bubble.append(item("small", " · Предпросмотр недоступен")); });
      }
    }
    feed.append(bubble);
  }
  feed.scrollTop = feed.scrollHeight;
}

function enter(username) {
  active = username;
  ui("body").value = "";
  ui("stickers").hidden = true;
  ui("sticker-toggle").setAttribute("aria-expanded", "false");
  show("chat");
  renderChat();
}

async function action(work) {
  if (busy) return;
  busy = true;
  try {
    await work();
  } catch (error) {
    status(String(error));
  } finally {
    busy = false;
  }
}

async function send(kind, text, target) {
  profile = await core.invoke("send", { target, kind, text });
  if (active === target) renderChat();
  renderList();
}

async function attach(file, gif, target) {
  let id;
  try {
    id = await core.invoke("begin_upload", { target, name: file.name, gif });
    const chunkSize = 256 * 1024;
    for (let offset = 0; offset < file.size; offset += chunkSize) {
      status(`Сохраняем вложение · ${Math.floor(100 * offset / file.size)}%`, true);
      const bytes = Array.from(new Uint8Array(await file.slice(offset, offset + chunkSize).arrayBuffer()));
      await core.invoke("upload_chunk", { id, offset, bytes });
    }
    profile = await core.invoke("finish_upload", { id, size: file.size });
    if (active === target) renderChat();
    renderList();
    status("Вложение сохранено на устройстве");
  } catch (error) {
    if (id) await core.invoke("cancel_upload", { id }).catch(() => {});
    throw error;
  }
}

async function setupBiometry() {
  const panel = ui("bio-settings");
  const input = ui("bio-password");
  input.value = "";
  panel.hidden = true;
  const state = await core.invoke("biometric_status").catch(() => null);
  if (!state || (!state.available && !state.enabled)) return;
  panel.hidden = false;
  input.hidden = state.enabled;
  input.required = !state.enabled;
  ui("bio-info").textContent = state.enabled
    ? "Биометрия включена. Парольная фраза по-прежнему работает."
    : "Подтверди парольную фразу. Открыть профиль сможет любой, чья биометрия добавлена на этом телефоне.";
  ui("bio-change").textContent = state.enabled ? "Отключить биометрию" : "Включить биометрию";
  panel.onsubmit = (event) => {
    event.preventDefault();
    action(async () => {
      const password = state.enabled ? null : input.value;
      input.value = "";
      await core.invoke("biometric_change", { password });
      await setupBiometry();
      status(state.enabled ? "Быстрый вход отключён" : "Быстрый вход включён");
    });
  };
}

function settings() {
  setupBiometry();
  ui("username").value = profile.username;
  show("settings");
}

function renderAccount(account) {
  const registered = account?.registered === true;
  ui("online-register").hidden = registered;
  ui("online-account").hidden = !registered;
  ui("online-search").hidden = !registered;
  ui("online-verify").hidden = true;
  ui("moon-server").value = account?.server ?? "";
  ui("online-name").value = account?.username ?? "";
  ui("online-handle").textContent = registered ? "@" + account.username : "";
  ui("online-code").textContent = registered ? account.fingerprint : "";
}

async function refreshThread() {
  if (refreshPending || ui("online-chat").hidden) return;
  refreshPending = true;
  const name = onlinePeer;
  try {
    const messages = await core.invoke("read_thread", { name });
    if (ui("online-chat").hidden || onlinePeer !== name) return;
    const encoded = JSON.stringify(messages);
    if (onlineHistory === encoded) return;
    onlineHistory = encoded;
    drawThread(ui("online-messages"), messages, onlineTarget(name));
  } catch (error) {
    if (!ui("online-chat").hidden && onlinePeer === name) status(String(error));
  } finally {
    refreshPending = false;
  }
}

function enterOnline(name) {
  clearInterval(onlineTimer);
  onlinePeer = name;
  onlineHistory = undefined;
  ui("online-body").value = "";
  ui("online-title").textContent = "@" + name;
  ui("online-messages")._rendered = undefined;
  ui("online-messages").replaceChildren();
  ui("online-verify").hidden = true;
  show("online-chat");
  refreshThread();
  onlineTimer = setInterval(refreshThread, 3000);
}

function setupOnline() {
  ui("online-link").onclick = () => action(async () => {
    renderAccount(await core.invoke("account"));
    show("online");
  });
  ui("online-back").onclick = () => show("online");
  ui("online-register").onsubmit = (event) => {
    event.preventDefault();
    action(async () => renderAccount(await core.invoke("register", {
      server: ui("moon-server").value, name: ui("online-name").value,
    })));
  };
  ui("online-search").onsubmit = (event) => {
    event.preventDefault();
    action(async () => {
      ui("online-verify").hidden = true;
      const peer = await core.invoke("find_user", { name: ui("online-contact").value });
      if (peer.verified) {
        enterOnline(peer.username);
      } else {
        onlinePeer = peer.username;
        ui("online-contact").value = "@" + peer.username;
        ui("peer-code").value = "";
        ui("online-verify").hidden = false;
        ui("peer-code").focus();
      }
    });
  };
  ui("online-verify").onsubmit = (event) => {
    event.preventDefault();
    action(async () => {
      const name = onlinePeer;
      await core.invoke("verify_user", { name, fingerprint: ui("peer-code").value });
      enterOnline(name);
    });
  };
  ui("online-composer").onsubmit = (event) => {
    event.preventDefault();
    action(async () => {
      const name = onlinePeer;
      const input = ui("online-body");
      const text = input.value;
      await core.invoke("send_text", { name, text });
      if (onlinePeer === name && input.value === text) input.value = "";
      await refreshThread();
    });
  };
}

function renderNearby(view) {
  nearbyView = view;
  const unlocked = Boolean(view.name);
  ui("nearby-open").hidden = !unlocked;
  ui("nearby-unlock").hidden = unlocked;
  ui("nearby-lock").hidden = !unlocked;
  ui("nearby-new-name").hidden = view.exists;
  ui("nearby-name").required = !view.exists;
  ui("nearby-unlock-button").textContent = view.exists ? "Открыть хранилище" : "Создать хранилище";
  ui("nearby-owner").textContent = unlocked ? "@" + view.name : "";
  ui("nearby-invitation").hidden = !view.invite;
  ui("nearby-composer").hidden = !view.invite;
  ui("nearby-audio").hidden = !view.invite;
  const invite = ui("nearby-invite");
  if (invite.value !== (view.invite ?? "")) {
    invite.value = view.invite ?? "";
    if (view.qr) ui("nearby-qr").src = "data:image/svg+xml," + encodeURIComponent(view.qr);
    else ui("nearby-qr").removeAttribute("src");
  }
  const peers = ui("nearby-peers");
  const selected = peers.value;
  const options = view.contacts.map(({invite: peer}) => {
    const option = item("option", "@" + peer.name + " · " + peer.address);
    option.value = peer.key;
    return option;
  });
  peers.replaceChildren(...options);
  if (options.some((option) => option.value === selected)) peers.value = selected;
  renderNearbyFeed();
}

function renderNearbyFeed() {
  const selected = ui("nearby-peers").value;
  const contact = nearbyView?.contacts.find(({invite}) => invite.key === selected);
  ui("nearby-thread").hidden = !contact;
  const state = JSON.stringify([selected, contact?.messages]);
  if (nearbyFeed === state) return;
  nearbyFeed = state;
  const rows = (contact?.messages ?? []).map(({packet,mine,delivered}) => ({text:packet.text,mine,delivered}));
  drawThread(ui("nearby-messages"), rows, nearbyTarget(selected));
}

async function updateNearby() {
  if (ui("nearby").hidden || !nearbyView?.name) return;
  const revision = nearbyRevision;
  const view = await core.invoke("nearby_status");
  if (revision === nearbyRevision && !busy && !ui("nearby").hidden) renderNearby(view);
}

async function tickNearby() {
  if (ui("nearby").hidden || busy || nearbySending || !nearbyView?.name || document.hidden) return;
  nearbySending = true;
  try {
    await updateNearby();
    await core.invoke("nearby_flush");
    if (!busy) await updateNearby();
  } catch (error) {
    if (!ui("nearby").hidden) status(String(error));
  } finally {
    nearbySending = false;
  }
}

function setupNearby() {
  const showSmsCode = (code = "") => {
    ui("nearby-sms-code").value = code;
    for (const id of ["nearby-sms-code", "nearby-sms-label", "nearby-sms-copy"]) ui(id).hidden = !code;
  };
  const clearSms = () => {
    showSmsCode();
    ui("nearby-sms-text").value = "";
    ui("nearby-sms-incoming").value = "";
  };
  ui("nearby-link").onclick = () => action(async () => {
    renderNearby(await core.invoke("nearby_status"));
    show("nearby");
    clearInterval(nearbyTimer);
    nearbyTimer = setInterval(tickNearby, 2500);
  });
  const lockNearby = async () => {
    nearbyRevision += 1;
    await core.invoke("nearby_lock");
    ui("nearby-body").value = "";
    ui("nearby-code").value = "";
    clearSms();
    renderNearby(await core.invoke("nearby_status"));
  };
  ui("nearby-lock").onclick = () => action(lockNearby);
  ui("nearby-back").onclick = () => action(async () => {
    clearInterval(nearbyTimer);
    await lockNearby();
    show("chat-list");
  });
  ui("nearby-unlock").onsubmit = (event) => {
    event.preventDefault();
    action(async () => {
      nearbyRevision += 1;
      const password = ui("nearby-password");
      const pending = core.invoke("nearby_unlock", {
        password: password.value, name: ui("nearby-name").value, address: ui("nearby-address").value,
      });
      password.value = "";
      renderNearby(await pending);
    });
  };
  ui("nearby-invite").onclick = () => ui("nearby-invite").select();
  ui("nearby-add").onsubmit = (event) => {
    event.preventDefault();
    action(async () => {
      const code = ui("nearby-code");
      renderNearby(await core.invoke("nearby_add", { invitation: code.value }));
      code.value = "";
    });
  };
  ui("nearby-peers").onchange = () => {
    ui("nearby-body").value = "";
    clearSms();
    renderNearbyFeed();
  };
  ui("nearby-sms-text").oninput = () => showSmsCode();
  ui("nearby-sms-prepare").onsubmit = (event) => {
    event.preventDefault();
    const key = ui("nearby-peers").value;
    const text = ui("nearby-sms-text").value;
    action(async () => {
      showSmsCode();
      const code = await core.invoke("nearby_sms_prepare", { key, text });
      if (ui("nearby-peers").value === key && ui("nearby-sms-text").value === text) showSmsCode(code);
    });
  };
  ui("nearby-sms-copy").onclick = async () => {
    const output = ui("nearby-sms-code");
    if (!output.value) return;
    try {
      await navigator.clipboard.writeText(output.value);
      status("Код скопирован. Вставь его целиком в обычную SMS.");
    } catch {
      output.focus();
      output.select();
      status("Код выделен. Скопируй его и вставь в обычную SMS.");
    }
  };
  ui("nearby-sms-import").onsubmit = (event) => {
    event.preventDefault();
    const key = ui("nearby-peers").value;
    const input = ui("nearby-sms-incoming");
    const code = input.value;
    action(async () => {
      renderNearby(await core.invoke("nearby_sms_import", { key, code }));
      if (input.value === code) input.value = "";
    });
  };
  ui("nearby-composer").onsubmit = (event) => {
    event.preventDefault();
    action(async () => {
      const body = ui("nearby-body");
      renderNearby(await core.invoke("nearby_queue", { key: ui("nearby-peers").value, text: body.value }));
      body.value = "";
    });
  };
}

function requestLocalAccess(mode) {
  const creating = mode === "create";
  const login = mode === "login";
  ui("access-name-field").hidden = !creating;
  ui("access-name").required = creating;
  ui("access-repeat-field").hidden = login;
  ui("access-repeat").required = !login;
  ui("access-warning").hidden = login;
  if (login) {
    ui("access-title").textContent = "Войти в Moon";
    ui("access-description").textContent = "Введи парольную фразу, чтобы открыть профиль и локальные чаты.";
    ui("access-submit").textContent = "Открыть профиль";
  } else if (!creating) {
    ui("access-title").textContent = "Защити свой профиль";
    ui("access-description").textContent = "Moon нашёл профиль на телефоне. Задай парольную фразу, чтобы зашифровать его вместе с историей чатов.";
    ui("access-submit").textContent = "Зашифровать профиль";
  }
  show("local-access");
  const bio = ui("bio-login");
  if (login) {
    core.invoke("biometric_status").then((state) => {
      bio.hidden = !(state.enabled && state.available);
    }).catch(() => { bio.hidden = true; });
    bio.onclick = async () => {
      const submit = ui("access-submit");
      if (submit.disabled) return;
      submit.disabled = bio.disabled = true;
      ui("access-error").hidden = true;
      ui("access-password").value = "";
      try {
        await core.invoke("biometric_login");
        await openChats();
      } catch (reason) {
        ui("access-error").textContent = String(reason);
        ui("access-error").hidden = false;
      } finally {
        submit.disabled = bio.disabled = false;
      }
    };
  }
  ui("local-access-form").onsubmit = async (event) => {
    event.preventDefault();
    const button = ui("access-submit");
    if (button.disabled) return;
    const password = ui("access-password");
    const repeat = ui("access-repeat");
    const error = ui("access-error");
    error.hidden = true;
    if (!login && password.value !== repeat.value) {
      error.textContent = "Парольные фразы не совпадают.";
      error.hidden = false;
      repeat.focus();
      return;
    }
    button.disabled = bio.disabled = true;
    try {
      await core.invoke("unlock_profile", {
        mode, name: ui("access-name").value, password: password.value,
      });
      ui("local-access-form").reset();
      await openChats();
    } catch (reason) {
      error.textContent = String(reason);
      error.hidden = false;
    } finally {
      password.value = "";
      repeat.value = "";
      button.disabled = bio.disabled = false;
    }
  };
}

async function start() {
  if (!core) {
    status("Запустите Moon через мобильную оболочку Tauri.", true);
    return;
  }
  const mode = await core.invoke("profile_mode");
  if (mode === "open") await openChats();
  else requestLocalAccess(mode);
}

async function openChats() {
  let stickers;
  [profile, stickers] = await core.invoke("snapshot");
  renderList();
  show("chat-list");
  for (const back of document.querySelectorAll(".back")) back.onclick = () => { ui("bio-password").value = ""; show("chat-list"); };
  setupAudio();
  setupOnline();
  setupNearby();
  ui("lock-profile").onclick = () => action(async () => {
    await core.invoke("lock_profile");
    window.location.reload();
  });
  ui("search").oninput = renderList;
  ui("preferences").onclick = settings;
  ui("profile-link").onclick = settings;
  ui("username-form").onsubmit = (event) => {
    event.preventDefault();
    action(async () => {
      profile = await core.invoke("set_username", { value: ui("username").value });
      ui("username").value = profile.username;
      renderList();
      status("Юзернейм сохранён");
    });
  };
  ui("new-chat").onsubmit = (event) => {
    event.preventDefault();
    action(async () => {
      const contact = ui("contact");
      profile = await core.invoke("open_chat", { value: contact.value });
      const name = contact.value.trim().replace(/^@/, "").toLowerCase();
      contact.value = "";
      renderList();
      enter(name);
    });
  };
  ui("composer").onsubmit = (event) => {
    event.preventDefault();
    action(async () => {
      const target = active;
      const input = ui("body");
      const value = input.value;
      await send("text", value, target);
      if (target === active && input.value === value) input.value = "";
    });
  };
  for (const sticker of stickers) {
    const button = item("button", sticker);
    const art = animatedSticker(sticker, false);
    if (art) button.replaceChildren(art);
    button.setAttribute("aria-label", "Отправить стикер " + (art?.title || sticker));
    button.onclick = () => action(() => send("sticker", sticker, active));
    ui("stickers").append(button);
  }
  ui("sticker-toggle").onclick = () => {
    const panel = ui("stickers");
    panel.hidden = !panel.hidden;
    ui("sticker-toggle").setAttribute("aria-expanded", String(!panel.hidden));
  };
  for (const [button, input, gif] of [["gif-button", "gif-file", true], ["file-button", "attachment-file", false]]) {
    ui(button).onclick = () => { if (!busy) ui(input).click(); };
    ui(input).onchange = () => {
      const file = ui(input).files[0];
      ui(input).value = "";
      if (file) action(() => attach(file, gif, active));
    };
  }
  ui("activate-fonts").onclick = () => {
    ui("font-options").hidden = false;
    ui("activate-fonts").hidden = true;
    status("Демо-доступ без оплаты");
  };
  ui("font-file").onchange = () => action(async () => {
    const input = ui("font-file");
    const file = input.files[0];
    input.value = "";
    if (!file) return;
    if (!/\.(ttf|otf)$/i.test(file.name) || file.size > 25 * 1024 * 1024) {
      throw new Error("Выберите файл .ttf или .otf размером до 25 МБ.");
    }
    const next = await new FontFace("MoonCustom", await file.arrayBuffer()).load();
    if (customFont) document.fonts.delete(customFont);
    customFont = next;
    document.fonts.add(next);
    document.documentElement.style.setProperty("--chat-font", "MoonCustom, system-ui, sans-serif");
    status("Шрифт применён до перезапуска приложения");
  });
  ui("reset-font").onclick = () => {
    if (customFont) document.fonts.delete(customFont);
    customFont = undefined;
    document.documentElement.style.removeProperty("--chat-font");
  };
}

start().catch((error) => status("Moon не запустился. " + String(error), true));
