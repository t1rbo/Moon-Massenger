// SPDX-License-Identifier: MPL-2.0
const VOICE = "~moon.audio.1/";
const SIGNAL = "~moon.call.1/";
const formats = { webm: "audio/webm", mp4: "audio/mp4", ogg: "audio/ogg" };
const byId = id => document.getElementById(id);
const uid = () => Array.from(crypto.getRandomValues(new Uint8Array(16)), n => n.toString(16).padStart(2, "0")).join("");
const duration = ms => [Math.floor(ms / 60000), Math.floor(ms / 1000) % 60].map(n => String(n).padStart(2, "0")).join(":");
const encode = bytes => {
  let result = "";
  for (let i = 0; i < bytes.length; i += 16384) result += String.fromCharCode(...bytes.subarray(i, i + 16384));
  return btoa(result);
};
const decode = data => Uint8Array.from(atob(data), c => c.charCodeAt(0));
const stopTracks = stream => stream?.getTracks().forEach(track => track.stop());

export function voiceParts(id, ms, format, data, online) {
  const chunk = online ? 20000 : 680000;
  const count = Math.ceil(data.length / chunk);
  return Array.from({ length: count }, (_, i) =>
    VOICE + [id, ms, format, i, count, data.slice(i * chunk, (i + 1) * chunk)].join(":"));
}

// Group only matching fragments from the same direction in this verified thread.
export function timeline(messages, onSignal) {
  const groups = new Map();
  const rows = [];
  for (const msg of messages) {
    if (msg.text.startsWith(SIGNAL)) {
      if (!msg.mine) onSignal(msg.text);
      continue;
    }
    if (!msg.text.startsWith(VOICE)) { rows.push(msg); continue; }
    const parts = msg.text.slice(VOICE.length).split(":");
    const [id, ms, fmt, index, count, data] = parts;
    if (parts.length !== 6 || !/^[a-f0-9]{32}$/.test(id) || !Object.hasOwn(formats, fmt) ||
        !/^\d{1,5}$/.test(ms) || +ms > 61000 || !/^\d{1,2}$/.test(count) || +count < 1 ||
        +count > 34 || !/^\d{1,2}$/.test(index) || +index >= +count || !data ||
        data.length > (+count === 1 ? 680000 : 20000) || !/^[A-Za-z0-9+/]+=*$/.test(data)) continue;
    const key = [msg.mine, id, ms, fmt, count].join(":");
    if (!groups.has(key)) {
      const note = { ...msg, text: "Голосовое", format: fmt, ms: +ms, parts: Array(+count).fill("") };
      groups.set(key, note);
      rows.push(note);
    }
    groups.get(key).parts[+index] = data;
  }
  return rows;
}

export function createAudio({ transmit, sendSignal, notify }) {
  let current;
  let playing;
  const seen = new Map();
  const panel = byId("audio-panel");
  const preview = byId("audio-preview");
  const remote = byId("audio-remote");
  const state = byId("audio-state");
  const clock = byId("audio-clock");
  const end = byId("audio-end");
  const mute = byId("audio-mute");
  const sound = byId("audio-sound");

  function clearPlayback() {
    if (!playing) return;
    playing.pause();
    URL.revokeObjectURL(playing.src);
    playing.removeAttribute("src");
    playing.hidden = true;
    playing = null;
  }

  function renderNote(bubble, note) {
    if (!note?.parts) return;
    bubble.classList.add("voice-note");
    const button = document.createElement("button");
    button.type = "button";
    button.disabled = note.parts.includes("");
    button.textContent = button.disabled ? "Запись загружена не полностью" : "▶  Голосовое · " + duration(note.ms);
    const audio = document.createElement("audio");
    audio.controls = true;
    audio.hidden = true;
    button.onclick = async () => {
      if (playing === audio) { clearPlayback(); return; }
      clearPlayback();
      try {
        const blob = new Blob([decode(note.parts.join(""))], { type: formats[note.format] });
        playing = audio;
        audio.src = URL.createObjectURL(blob);
        audio.hidden = false;
        await audio.play();
      } catch {
        if (playing === audio) { clearPlayback(); notify("Это устройство не смогло воспроизвести запись."); }
      }
    };
    bubble.replaceChildren(button, audio);
  }

  function controls(...ids) {
    for (const id of ["accept", "mute", "stop", "send"]) byId("audio-" + id).hidden = !ids.includes(id);
    byId("audio-orb").classList.toggle("live", ids.includes("stop") || ids.includes("mute"));
  }

  function open(target, id, label) {
    if (current) return null;
    clearPlayback();
    const session = { target, id, previous: document.activeElement };
    current = session;
    byId("audio-name").textContent = target.label;
    state.textContent = label;
    end.textContent = "Отмена";
    end.disabled = false;
    clock.textContent = "";
    sound.hidden = true;
    panel.hidden = false;
    for (const screen of document.querySelectorAll(".screen")) screen.inert = true;
    controls();
    end.focus();
    return session;
  }

  function signal(s, type, sdp = "") {
    const payload = encode(new TextEncoder().encode(JSON.stringify({ id:s.id, at:Date.now(), type, sdp })));
    if (payload.length > 15950) throw Error("Слишком много сетевых адресов для звонка.");
    return sendSignal(s.target, SIGNAL + payload);
  }

  function finish(s, reason, tell = true) {
    if (!s || current !== s) return;
    current = null;
    clearTimeout(s.deadline);
    clearTimeout(s.disconnect);
    clearInterval(s.timer);
    clearInterval(s.quality);
    if (s.recorder?.state === "recording") s.recorder.stop();
    stopTracks(s.stream);
    s.pc?.close();
    if (tell && s.call && s.announced) signal(s, "end").catch(() => {});
    remote.srcObject = null;
    preview.pause();
    preview.hidden = true;
    if (s.url) URL.revokeObjectURL(s.url);
    preview.removeAttribute("src");
    panel.hidden = true;
    for (const screen of document.querySelectorAll(".screen")) screen.inert = false;
    s.previous?.focus();
    if (reason) notify(reason);
  }

  function timer(s) {
    s.start = performance.now();
    clock.textContent = "00:00";
    s.timer = setInterval(() => { clock.textContent = duration(performance.now() - s.start); }, 300);
  }

  async function microphone(s) {
    if (!navigator.mediaDevices?.getUserMedia) throw Error("Микрофон недоступен в этом WebView. Обнови систему и WebView.");
    const stream = await navigator.mediaDevices.getUserMedia({
      video: false,
      audio: {
        echoCancellation: true, noiseSuppression: true, autoGainControl: true,
        channelCount: { ideal: 1 }, sampleRate: { ideal: 48000 }
      }
    });
    if (current !== s || document.hidden) { stopTracks(stream); throw Error("Микрофон выключен."); }
    s.stream = stream;
    const input = stream.getAudioTracks()[0];
    if ("contentHint" in input) input.contentHint = "speech";
    input.onended = () => finish(s, "Микрофон отключён.");
    return stream;
  }

  function failed(s, error) {
    finish(s, error?.name === "NotAllowedError" ?
      "Разреши Moon доступ к микрофону в настройках телефона." : String(error?.message || error));
  }

  async function record(target) {
    const s = open(target, uid(), "Доступ к микрофону…");
    if (!s) return;
    try {
      if (!window.MediaRecorder) throw Error("Запись аудио недоступна на устройстве.");
      const mimeType = ["audio/webm;codecs=opus", "audio/ogg;codecs=opus", "audio/mp4"]
        .find(type => MediaRecorder.isTypeSupported(type));
      if (!mimeType) throw Error("Нет совместимого аудиокодека.");
      const stream = await microphone(s);
      const recorder = new MediaRecorder(stream, { mimeType, audioBitsPerSecond: 48000 });
      s.recorder = recorder;
      const chunks = [];
      let size = 0;
      recorder.ondataavailable = e => {
        if (current !== s || !e.data.size) return;
        chunks.push(e.data);
        size += e.data.size;
        if (size > 500000) finish(s, "Запись слишком большая. Попробуй более короткую.");
      };
      recorder.onerror = () => finish(s, "Ошибка записи звука.");
      recorder.onstop = () => {
        if (current !== s) return;
        clearInterval(s.timer);
        clearTimeout(s.deadline);
        stopTracks(stream);
        if (!size || s.ms < 350 || !s.ms) { finish(s, "Не удалось записать голос. Попробуй ещё раз."); return; }
        s.clip = new Blob(chunks, { type:mimeType });
        s.format = mimeType.split(";")[0].split("/")[1];
        s.url = URL.createObjectURL(s.clip);
        preview.src = s.url;
        preview.hidden = false;
        state.textContent = "Прослушай перед отправкой";
        clock.textContent = duration(s.ms);
        controls("send");
      };
      const stop = () => {
        if (current !== s || recorder.state !== "recording") return;
        s.ms = Math.min(60000, Math.round(performance.now() - s.start));
        recorder.stop();
        stopTracks(stream);
      };
      byId("audio-stop").onclick = stop;
      recorder.start(1000);
      timer(s);
      s.deadline = setTimeout(stop, 60000);
      state.textContent = "Идёт запись · до 1 минуты";
      controls("stop");
    } catch (error) { failed(s, error); }
  }

  byId("audio-send").onclick = async () => {
    const s = current;
    if (!s?.clip || s.sending) return;
    s.sending = true;
    preview.pause();
    controls();
    end.disabled = true;
    state.textContent = "Отправляем…";
    try {
      const data = encode(new Uint8Array(await s.clip.arrayBuffer()));
      const parts = voiceParts(s.id, s.ms, s.format, data, s.target.mode === "online");
      await transmit(s.target, parts, s);
      finish(s);
    } catch (error) {
      if (current !== s) return;
      state.textContent = "Не отправлено. Повтори отправку.";
      end.disabled = false;
      s.sending = false;
      controls("send");
      notify(String(error));
    }
  };

  function iceServers(mode) {
    const url = byId("ice-url").value.trim();
    if (mode !== "online" || !url) return [];
    if (!/^(stun|turn|turns):[a-z0-9.\-]+(:\d{1,5})?(\?transport=(udp|tcp))?$/i.test(url)) {
      throw Error("Проверь адрес STUN или TURN в настройках «Онлайн».");
    }
    const ice = { urls: url };
    if (/^turn/i.test(url)) {
      ice.username = byId("ice-user").value;
      ice.credential = byId("ice-password").value;
    }
    return [ice];
  }

  async function playRemote(s) {
    if (current !== s) return;
    try { await remote.play(); }
    catch { if (current === s) sound.hidden = false; }
  }

  function timeout(s, ms) {
    clearTimeout(s.deadline);
    s.deadline = setTimeout(() => finish(s, "Нет соединения. Проверь сеть и доступность собеседника."), ms);
  }

  async function connect(s) {
    if (current !== s || s.connecting) return;
    s.connecting = true;
    controls();
    state.textContent = "Подключение…";
    timeout(s, 50000);
    try {
      if (!window.RTCPeerConnection) throw Error("WebRTC недоступен на устройстве.");
      const stream = await microphone(s);
      const pc = new RTCPeerConnection({ iceServers:iceServers(s.target.mode), bundlePolicy:"max-bundle" });
      s.pc = pc;
      pc.ontrack = event => {
        if (current !== s || event.track.kind !== "audio") return;
        remote.srcObject = new MediaStream([event.track]);
        playRemote(s);
      };
      pc.onconnectionstatechange = () => {
        if (current !== s) return;
        clearTimeout(s.disconnect);
        if (pc.connectionState === "connected") {
          clearTimeout(s.deadline);
          if (!s.timer) timer(s);
          state.textContent = "Разговор";
          if (!s.quality) s.quality = setInterval(async () => {
            try {
              const stats = await pc.getStats();
              if (current !== s || pc.connectionState !== "connected") return;
              const audio = [...stats.values()].find(r => r.type === "inbound-rtp" && r.kind === "audio");
              if (!audio) return;
              const lost = Math.max(0, audio.packetsLost - (s.lastLost ?? 0));
              const received = audio.packetsReceived - (s.lastReceived ?? 0);
              s.lastLost = audio.packetsLost;
              s.lastReceived = audio.packetsReceived;
              const weak = received === 0 || lost > (lost + received) * .05 || audio.jitter > .08;
              state.textContent = weak ? "Нестабильная связь" : "Разговор";
            } catch { /* Older WebViews may not expose audio statistics. */ }
          }, 3000);
        } else if (pc.connectionState === "disconnected") {
          state.textContent = "Восстанавливаем соединение…";
          s.disconnect = setTimeout(() => finish(s, "Связь прервалась"), 10000);
        } else if (["failed","closed"].includes(pc.connectionState)) {
          finish(s, "Не удалось установить соединение. Для разных сетей может понадобиться TURN.");
        }
      };
      const track = stream.getAudioTracks()[0];
      pc.addTrack(track, stream);
      const transceiver = pc.getTransceivers()[0];
      const codecs = window.RTCRtpReceiver?.getCapabilities?.("audio")?.codecs ?? [];
      if (transceiver.setCodecPreferences && codecs.some(c => c.mimeType.toLowerCase() === "audio/opus")) {
        const priority = c => c.mimeType.toLowerCase() === "audio/opus" ? 0 : 1;
        try { transceiver.setCodecPreferences([...codecs].sort((a,b) => priority(a) - priority(b))); }
        catch { /* Keep the device's supported codec order. */ }
      }
      mute.textContent = "Выключить микрофон";
      mute.onclick = () => {
        track.enabled = !track.enabled;
        mute.textContent = track.enabled ? "Выключить микрофон" : "Включить микрофон";
        byId("audio-orb").classList.toggle("live", track.enabled);
      };
      controls("mute");
      end.textContent = "Завершить";
      if (s.offer) await pc.setRemoteDescription({ type:"offer", sdp:s.offer });
      await pc.setLocalDescription(s.offer ? await pc.createAnswer() : await pc.createOffer());
      // One authenticated message per description, including gathered ICE candidates.
      if (pc.iceGatheringState !== "complete") await new Promise(resolve => {
        const done = () => { clearTimeout(limit); pc.onicegatheringstatechange = null; resolve(); };
        const limit = setTimeout(done, 7000);
        pc.onicegatheringstatechange = () => { if (pc.iceGatheringState === "complete") done(); };
      });
      if (current !== s) return;
      if (!pc.localDescription.sdp.includes("a=candidate:")) throw Error("Нет доступного сетевого адреса для звонка.");
      s.announced = true;
      if (!s.offer) state.textContent = "Вызов…";
      await signal(s, pc.localDescription.type, pc.localDescription.sdp);
    } catch (error) { failed(s, error); }
  }

  function incoming(target, text) {
    if (!target || document.hidden || !text.startsWith(SIGNAL) || text.length > 16000) return;
    let payload;
    try { payload = JSON.parse(new TextDecoder().decode(decode(text.slice(SIGNAL.length)))); }
    catch { return; }
    const { id, type, at, sdp } = payload || {};
    const now = Date.now();
    if (typeof id !== "string" || !/^[a-f0-9]{32}$/.test(id) || !Number.isFinite(at) || Math.abs(now - at) > 45000 ||
        !["offer","answer","end"].includes(type)) return;
    if (type !== "end" && (typeof sdp !== "string" || !sdp.startsWith("v=0") ||
        sdp.match(/^m=/gm)?.length !== 1 || !/^m=audio /m.test(sdp))) return;
    for (const [key, expiry] of seen) if (expiry < now) seen.delete(key);
    const key = [target.mode, target.peer, id].join(":");
    if (seen.has(key + type) || seen.has(key + "end")) return;
    seen.set(key + type, now + 95000);
    const s = current;
    if (type === "offer") {
      if (s) { signal({ id, target }, "end").catch(() => {}); return; }
      const next = open(target, id, "Входящий аудиозвонок");
      next.call = next.announced = true;
      next.offer = sdp;
      controls("accept");
      end.textContent = "Отклонить";
      timeout(next, Math.max(1000, 45000 - (now - at)));
      byId("audio-accept").onclick = () => connect(next);
      return;
    }
    if (!s?.call || s.id !== id || s.target.peer !== target.peer || s.target.mode !== target.mode) return;
    if (type === "end") { finish(s, "Звонок завершён", false); return; }
    if (!s.offer && s.pc?.signalingState === "have-local-offer") {
      state.textContent = "Соединяем…";
      s.pc.setRemoteDescription({ type:"answer", sdp }).catch(err => failed(s, err));
    }
  }

  function call(target) {
    const s = open(target, uid(), "Подключение…");
    if (s) { s.call = true; connect(s); }
  }

  sound.onclick = () => { sound.hidden = true; playRemote(current); };
  end.onclick = () => finish(current);
  function shutdown() {
    clearPlayback();
    if (!current?.sending) finish(current);
  }
  document.addEventListener("visibilitychange", () => { if (document.hidden) shutdown(); });
  window.addEventListener("pagehide", shutdown);
  document.addEventListener("keydown", e => {
    if (e.key === "Escape" && current && !current.sending) finish(current);
  });
  return { record, call, incoming, renderNote, clearPlayback, shutdown };
}
