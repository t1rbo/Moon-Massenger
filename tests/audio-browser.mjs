// SPDX-License-Identifier: MPL-2.0
// Run from the repository root with CHROME_PATH pointing to Chrome.
import { createServer } from "node:http";
import { spawn } from "node:child_process";
import { readFileSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

function setup() {
  const me = Number(location.search.slice(1));
  const other = 1 - me;
  const view = {name:"peer" + me, contacts:[{invite:{key:"peer" + other, name:"peer" + other}, messages:[]}], invite:"test"};
  window.captured = [];
  window.pcs = [];
  const media = navigator.mediaDevices;
  const get = media.getUserMedia.bind(media);
  media.getUserMedia = async opts => {
    if (opts.video) throw Error("Unexpected video");
    const stream = await get(opts);
    window.captured.push(...stream.getTracks());
    return stream;
  };
  window.RTCPeerConnection = class extends RTCPeerConnection {
    constructor(...args) { super(...args); window.pcs.push(this); }
  };
  window.__TAURI__ = {core:{invoke:async (command,args) => {
    switch (command) {
      case "profile_mode": return "open";
      case "snapshot": return [{username:view.name, chats:[]}, []];
      case "nearby_status": return view;
      case "nearby_flush": return;
      case "nearby_signal": parent.inboxes[other].push([view.name, args.text]); return;
      case "nearby_signals": return parent.inboxes[me].splice(0);
      case "nearby_queue":
        view.contacts[0].messages.push({packet:args, mine:true, delivered:true});
        parent.notes[other].push(args.text);
        return view;
      default: throw Error(command);
    }
  }}};
  setInterval(() => {
    for (const text of parent.notes[me].splice(0)) view.contacts[0].messages.push({packet:{text}, mine:false, delivered:true});
  }, 100);
}

async function exercise() {
  window.inboxes = [[],[]];
  window.notes = [[],[]];
  const wait = ms => new Promise(resolve => setTimeout(resolve,ms));
  const frames = [0,1].map(index => {
    const f = document.createElement("iframe");
    f.width = 390;
    f.height = 830;
    f.src = "/app?" + index;
    document.body.append(f);
    return f.contentWindow;
  });
  const [a,b] = frames;
  const el = (frame,id) => frame.document.getElementById(id);
  const until = async (label, test) => {
    for (let i=0;i<150;i++) {
      if (test()) return;
      await wait(100);
    }
    throw Error(label + " " + frames.map(w => [el(w,"audio-state")?.textContent,el(w,"status")?.textContent]));
  };
  try {
    await until("load", () => frames.every(w => el(w,"nearby-link")?.onclick));
    for (const w of frames) el(w,"nearby-link").click();
    await until("nearby", () => frames.every(w => !el(w,"nearby").hidden));
    el(a,"nearby-voice").click();
    await until("record", () => !el(a,"audio-stop").hidden);
    await wait(1450);
    el(a,"audio-stop").click();
    await until("preview", () => !el(a,"audio-preview").hidden);
    if (a.captured.some(t => t.readyState !== "ended")) throw Error("Recording mic left on");
    el(a,"audio-send").click();
    await until("delivery", () => b.document.querySelector(".voice-note button"));
    b.document.querySelector(".voice-note button").click();
    await until("playback", () => b.document.querySelector(".voice-note audio").currentTime > 0.2);
    el(a,"nearby-call").click();
    await until("incoming", () => !el(b,"audio-accept").hidden);
    if (b.captured.length) throw Error("Mic active before answer");
    el(b,"audio-accept").click();
    await until("connect", () => frames.every(w => w.pcs[0]?.connectionState === "connected"));
    await wait(1600);
    const report = [];
    for (const w of frames) {
      const stats = await w.pcs[0].getStats();
      const inbound = [...stats.values()].find(r => r.type === "inbound-rtp" && r.kind === "audio");
      if (!(inbound?.bytesReceived > 0 && inbound.totalAudioEnergy > 0)) throw Error("No incoming sound");
      report.push([stats.get(inbound.codecId)?.mimeType, inbound.bytesReceived, inbound.packetsLost]);
    }
    el(a,"audio-mute").click();
    if (a.captured.at(-1).enabled) throw Error("Mute failed");
    el(a,"audio-end").click();
    await until("stop", () => frames.every(w => w.captured.every(t => t.readyState==="ended") && el(w,"audio-panel").hidden));
    el(a,"nearby-call").click();
    await until("second incoming", () => !el(b,"audio-accept").hidden);
    el(b,"audio-end").click();
    await until("decline", () => el(a,"audio-panel").hidden);
    if (b.captured.length !== 1) throw Error("Declined call opened mic");
    await fetch("/result", {method:"POST",body:JSON.stringify({pass:true,report})});
  } catch (e) {
    await fetch("/result",{method:"POST",body:JSON.stringify({pass:false,error:String(e)})});
  }
}

const profile = mkdtempSync(join(tmpdir(),"moon-audio-"));
const files = new Map([["/moon.js","text/javascript"],["/audio.js","text/javascript"],["/moon.css","text/css"],["/moon-avatar.png","image/png"]]);
const server = createServer((req,res) => {
  const path = req.url.split("?")[0];
  if (path === "/result") {
    let body = "";
    req.on("data",buf => body += buf);
    req.on("end",() => {res.end(); console.log(body); finish(JSON.parse(body).pass ? 0 : 1);});
  } else if (path === "/") {
    res.setHeader("Content-Type","text/html; charset=utf-8");
    res.end('<body><script>('+exercise.toString()+')()</script>');
  } else if (path === "/app") {
    res.setHeader("Content-Type","text/html; charset=utf-8");
    res.end(readFileSync("mobile/index.html","utf8").replace("<head>",()=>"<head><script>("+setup.toString()+")()</script>"));
  } else if(files.has(path)) {
    res.setHeader("Content-Type",files.get(path));
    res.end(readFileSync("mobile"+path));
  } else {res.writeHead(404);res.end();}
});
let chrome;
const timeout = setTimeout(() => finish(1),60000);
function finish(code) {
  clearTimeout(timeout);
  chrome?.kill();
  server.close();
  server.closeAllConnections();
  process.exitCode = code;
}
server.listen(0,"127.0.0.1",() => {
  chrome = spawn(process.env.CHROME_PATH,["--headless","--no-first-run","--disable-background-networking",
    "--disable-extensions","--user-data-dir="+profile,"--use-fake-device-for-media-stream","--use-fake-ui-for-media-stream",
    "--autoplay-policy=no-user-gesture-required","--mute-audio","--window-size=1024,920",
    "http://127.0.0.1:"+server.address().port+"/"],{windowsHide:true,stdio:"ignore"});
  chrome.once("exit",() => { try { rmSync(profile,{recursive:true,force:true,maxRetries:3}); } catch {} });
});
