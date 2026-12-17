// SPDX-License-Identifier: MPL-2.0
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

function status(value, persistent = false) {
  clearTimeout(toast);
  ui("status").textContent = value;
  ui("status").hidden = !value;
  if (value && !persistent) toast = setTimeout(() => status(""), 4500);
}

function show(id) {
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
    details.append(item("b", chat.title), item("small", chat.messages.at(-1)?.text ?? "Сообщений пока нет"));
    row.append(item("span", initials(chat), "avatar"), details);
    row.addEventListener("click", () => enter(chat.username));
    ui("chats").append(row);
  }
  if (!ui("chats").childElementCount) ui("chats").append(item("small", "Чаты не найдены"));
}

function renderChat() {
  const chat = profile.chats.find((entry) => entry.username === active);
  const feed = ui("messages");
  ui("chat-avatar").textContent = initials(chat);
  ui("chat-title").textContent = chat.title;
  ui("chat-handle").textContent = "@" + chat.username;
  feed.replaceChildren();
  if (!chat.messages.length) feed.append(item("p", "Здесь появятся сообщения", "empty"));
  for (const message of chat.messages) {
    const bubble = item("div", message.text, "bubble");
    if (message.kind === "sticker") bubble.classList.add("sticker");
    if (message.attachment) {
      const bytes = new Intl.NumberFormat("ru").format(message.attachment.bytes);
      bubble.textContent = `${message.text}\n${bytes} Б`;
      if (message.kind === "gif") {
        core.invoke("gif_data", { id: message.attachment.id }).then((bytes) => {
          if (!bubble.isConnected) return;
          const gif = item("img", "");
          gif.src = core.convertFileSrc(path);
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
    const feed = ui("online-messages");
    feed.replaceChildren(...messages.map(({text, mine}) => item("p", text, mine ? "bubble" : "bubble incoming")));
    if (!messages.length) feed.append(item("p", "Сообщений пока нет", "empty"));
    feed.scrollTop = feed.scrollHeight;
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
  const feed = ui("nearby-messages");
  feed.replaceChildren(...(contact?.messages ?? []).map(({packet, mine, delivered}) => {
    const bubble = item("p", packet.text, mine ? "bubble" : "bubble incoming");
    if (mine) bubble.append(item("small", delivered ? " · Доставлено" : " · В очереди"));
    return bubble;
  }));
  if (!feed.childElementCount) feed.append(item("p", "Сообщений пока нет", "empty"));
  feed.scrollTop = feed.scrollHeight;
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
    button.setAttribute("aria-label", "Отправить стикер " + sticker);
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
