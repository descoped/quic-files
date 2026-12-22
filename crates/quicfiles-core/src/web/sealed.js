// QuicFiles, sealed link: this page opens the file in the recipient's browser.
//
// The key is the part of the link after "#", which browsers never send to a server: Cloudflare and the
// sender's web side see only sealed pieces. A worker (sealed-worker.js) fetches the pieces one by one,
// opens each, and writes it to the browser's own storage for this site, so a download that drops goes on
// from the last piece it has, even after the page or the computer restarts. When all are in, the file is
// handed to the browser's Downloads.
"use strict";
(() => {
  const token = location.pathname.split("/")[1];
  const base = "/" + token;
  const keyText = location.hash.slice(1);

  // On the passphrase page: send the key along through the form's round trip, so it is back afterwards.
  const form = document.querySelector("form[action$='/unlock']");
  if (form) {
    form.action = base + "/unlock" + location.hash;
    return;
  }

  const $ = (id) => document.getElementById(id);
  const part = "quicfiles-" + token + ".part";
  const META = new TextEncoder().encode("quicfiles sealed 1 meta");

  function say(text, error) {
    const status = $("status");
    status.textContent = text;
    status.className = error ? "err" : "";
  }

  function stop(text) {
    say(text, true);
    $("go").hidden = true;
  }

  function fromBase64url(text) {
    try {
      const b64 = text.replaceAll("-", "+").replaceAll("_", "/") + "===".slice((text.length + 3) % 4);
      return Uint8Array.from(atob(b64), (c) => c.codePointAt(0));
    } catch {
      return null;
    }
  }

  function human(n) {
    const units = ["bytes", "KB", "MB", "GB", "TB"];
    let i = 0;
    while (n >= 1000 && i < units.length - 1) {
      n /= 1000;
      i++;
    }
    if (i === 0) {
      return `${n} ${units[i]}`;
    }
    return `${n.toFixed(n < 10 ? 1 : 0)} ${units[i]}`;
  }

  function ended(status) {
    if (status === 409) {
      return "The file changed at the sender's end, so it is not sent. Ask the sender to share it again.";
    }
    return "This link no longer works: it was used up, ran out of time or was stopped. Ask the sender for a new one.";
  }

  async function storageDir() {
    if (!navigator.storage?.getDirectory || !window.Worker) {
      return null;
    }
    try {
      return await navigator.storage.getDirectory();
    } catch {
      return null;
    }
  }

  async function partSize(root) {
    try {
      return (await (await root.getFileHandle(part)).getFile()).size;
    } catch {
      return 0;
    }
  }

  // Copies of other links' files left behind more than a week ago are removed.
  async function tidy(root) {
    const week = 7 * 24 * 3600 * 1000;
    try {
      for await (const [name, handle] of root.entries()) {
        if (name !== part && name.startsWith("quicfiles-") && handle.kind === "file") {
          if (Date.now() - (await handle.getFile()).lastModified > week) {
            await root.removeEntry(name);
          }
        }
      }
    } catch {
      // Tidying is a courtesy; a browser without entries() keeps them.
    }
  }

  async function main() {
    const raw = fromBase64url(keyText);
    if (raw?.length !== 32) {
      $("what").textContent = "";
      return stop("This link is incomplete: the part after # is missing or cut short. Copy the whole link from the message again.");
    }
    if (!window.isSecureContext || !window.crypto || !crypto.subtle) {
      return stop("This page must be opened over https.");
    }
    const key = await crypto.subtle.importKey("raw", raw, "AES-GCM", false, ["decrypt"]);

    let res;
    try {
      res = await fetch(base + "/meta", { cache: "no-store", credentials: "same-origin" });
    } catch {
      return stop("Cannot reach the sender just now. Reload the page in a moment.");
    }
    if (res.status === 401) {
      location.reload();
      return;
    }
    if (!res.ok) {
      return stop(ended(res.status));
    }
    let meta;
    try {
      const sealed = new Uint8Array(await res.arrayBuffer());
      const plain = await crypto.subtle.decrypt(
        { name: "AES-GCM", iv: sealed.subarray(0, 12), additionalData: META },
        key,
        sealed.subarray(12),
      );
      meta = JSON.parse(new TextDecoder().decode(plain));
    } catch {
      $("what").textContent = "";
      return stop("This link's key does not fit: the part after # was changed. Copy the whole link from the message again.");
    }

    $("name").textContent = meta.name;
    document.title = meta.name;
    const files = meta.zipped_files === 1 ? "1 file" : `${meta.zipped_files} files`;
    $("what").textContent = meta.zipped_files ? `${human(meta.size)}, a folder of ${files} as a zip` : human(meta.size);
    $("sha").textContent = meta.sha256;
    $("sum").hidden = false;

    const root = await storageDir();
    if (!root) {
      return stop("This browser cannot hold the download. Open the link in a current Chrome, Edge, Firefox or Safari, not in a private window.");
    }
    // Best effort: what cannot be tidied now is tried again on the next visit.
    tidy(root).catch(() => {});

    const have = await partSize(root);
    if (have === meta.size && meta.size > 0) {
      return finished(root, meta, "This file is already in this browser.");
    }
    const go = $("go");
    if (have > 0) {
      go.textContent = `Continue the download (${Math.floor((100 * have) / meta.size)}% here)`;
    }
    go.hidden = false;
    go.onclick = () => download(root, raw, meta);
  }

  // How much more the browser can keep for this site, or null when it does not say.
  async function room() {
    try {
      const { quota, usage } = await navigator.storage.estimate();
      return quota === undefined || usage === undefined ? null : Math.max(0, quota - usage);
    } catch {
      return null;
    }
  }

  async function download(root, raw, meta) {
    const have = await partSize(root);
    const free = await room();
    if (free !== null && free < meta.size - have) {
      return say(
        `This browser can keep about ${human(free)} more for this site, and the file needs ` +
          `${human(meta.size - have)}. Free some disk space, or open the link in another browser.`,
        true,
      );
    }
    $("go").hidden = true;
    $("bar").hidden = false;
    say("");
    const leaving = (e) => e.preventDefault();
    addEventListener("beforeunload", leaving);
    const started = { at: performance.now(), done: have };

    const worker = new Worker(base + "/sealed-worker.js");
    const fail = (text) => {
      removeEventListener("beforeunload", leaving);
      worker.terminate();
      say(text, true);
      $("go").textContent = "Try again";
      $("go").hidden = false;
    };
    // The worker did not load (the link ended meanwhile, or the connection dropped), or it broke.
    worker.onerror = (e) => {
      e.preventDefault();
      $("bar").hidden = true;
      fail("The download could not start: the link may have ended, or the connection dropped. Try again; nothing received is lost.");
    };
    worker.onmessage = (e) => {
      const m = e.data;
      if (m.type === "progress") {
        $("progress").value = meta.size ? Math.floor((1000 * m.done) / meta.size) : 1000;
        const secs = (performance.now() - started.at) / 1000;
        // Less than there was at first when a piece kept only in part is fetched again whole.
        const speed = secs > 1 ? `, ${human(Math.max(0, m.done - started.done) / secs)}/s` : "";
        $("count").textContent = `${human(m.done)} of ${human(meta.size)}${speed}`;
        say("");
      } else if (m.type === "retry") {
        const why = m.busy ? "Someone else is downloading this just now." : "The connection dropped.";
        say(`${why} Trying again in ${Math.round(m.wait / 1000)} s; nothing received is lost.`);
      } else if (m.type === "error") {
        fail(m.text);
      } else if (m.type === "done") {
        removeEventListener("beforeunload", leaving);
        worker.terminate();
        finished(root, meta, "").catch((err) => say(`The file arrived but could not be saved: ${err}`, true));
      }
    };
    worker.postMessage({ base, raw, meta, part });
  }

  async function finished(root, meta, note) {
    $("go").hidden = true;
    $("bar").hidden = true;
    $("after").hidden = false;
    $("save").onclick = () => save(root, meta);
    $("forget").onclick = async () => {
      await root.removeEntry(part);
      $("after").hidden = true;
      say("The browser's copy is removed. The file stays where you saved it.");
    };
    say(note || "Done: every piece arrived and opened. Saving it to your Downloads.");
    if (!note) {
      await save(root, meta);
    }
  }

  async function save(root, meta) {
    const file = await (await root.getFileHandle(part)).getFile();
    const a = document.createElement("a");
    a.href = URL.createObjectURL(file);
    a.download = meta.name;
    document.body.append(a);
    a.click();
    a.remove();
  }

  main().catch((e) => stop("Something went wrong in this browser: " + e));
})();
