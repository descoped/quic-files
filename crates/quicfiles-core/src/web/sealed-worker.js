// QuicFiles, sealed link: fetches the file's pieces in order, opens each with the key, and writes it to the
// browser's own storage for this site. A piece that does not open (changed on the way, moved, cut short) is
// never written: the download stops. A connection that drops is tried again, from the same piece.
"use strict";

const CHUNK_AAD = new TextEncoder().encode("quicfiles sealed 1 chunk");

class Fatal extends Error {}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

// What piece i is sealed with besides the key: its place, and whether it is the last.
function aad(i, last) {
  const out = new Uint8Array(CHUNK_AAD.length + 9);
  out.set(CHUNK_AAD);
  new DataView(out.buffer).setBigUint64(CHUNK_AAD.length, BigInt(i));
  out[out.length - 1] = last ? 1 : 0;
  return out;
}

function ended(status) {
  if (status === 401) {
    return "The passphrase is needed again: reload the page.";
  }
  if (status === 409) {
    return "The file changed at the sender's end, so the rest is not sent. Ask the sender to share it again.";
  }
  return "This link no longer works: it was used up, ran out of time or was stopped. Ask the sender for a new one.";
}

// Opens piece i with the key: only a piece sealed as this one, of the size it should have, is ever written.
async function open(body, key, i, last, want) {
  let plain;
  try {
    plain = new Uint8Array(
      await crypto.subtle.decrypt(
        { name: "AES-GCM", iv: body.subarray(0, 12), additionalData: aad(i, last) },
        key,
        body.subarray(12),
      ),
    );
  } catch {
    throw new Fatal(
      "A piece of the file did not match its seal: it was changed on the way. The download stopped, and the changed piece was not kept.",
    );
  }
  if (plain.byteLength !== want) {
    throw new Fatal("A piece of the file had the wrong size. The download stopped.");
  }
  return plain;
}

// Writes all of plain at the place given: a write may take only a part of it, as when the disk is nearly full.
async function writeAll(handle, plain, at) {
  let written = 0;
  while (written < plain.byteLength) {
    const n = await handle.write(plain.subarray(written), { at: at + written });
    if (!(n > 0)) {
      throw new DOMException("nothing was written", "QuotaExceededError");
    }
    written += n;
  }
}

// Why the browser did not open its copy of the file for writing.
function notOpened(err) {
  // Held by another worker: Safari calls it InvalidStateError, the others NoModificationAllowedError.
  if (["NoModificationAllowedError", "InvalidStateError"].includes(err?.name)) {
    return new Fatal("This file is downloading in another tab or window. Go on there, or close it and reload this page.");
  }
  // Refused, or not there at all: a private window or an older browser.
  if (["SecurityError", "NotAllowedError", "TypeError"].includes(err?.name)) {
    return new Fatal(
      "This browser cannot hold the download. Open the link in a current Chrome, Edge, Firefox or Safari, not in a private window.",
    );
  }
  return err;
}

// What to tell the recipient when the download stops.
function explain(err) {
  if (err instanceof Fatal) {
    return err.message;
  }
  if (err?.name === "QuotaExceededError") {
    return "The browser ran out of room for this site. Free some disk space, then try again: what arrived is kept.";
  }
  return "The download stopped: " + err + ". Try again: what arrived is kept.";
}

async function fetchPiece(base, key, i, meta) {
  const last = i === meta.chunks - 1;
  const want = last ? meta.size - (meta.chunks - 1) * meta.chunk_size : meta.chunk_size;
  let wait = 1000;
  for (;;) {
    let body = null;
    let busy = false;
    try {
      const res = await fetch(`${base}/chunk/${i}`, { cache: "no-store", credentials: "same-origin" });
      if ([401, 404, 409, 410].includes(res.status)) {
        throw new Fatal(ended(res.status));
      }
      // The downloads left are all under way elsewhere: wait for one to end or to be given up.
      busy = res.status === 423;
      if (res.ok) {
        body = new Uint8Array(await res.arrayBuffer());
      }
    } catch (e) {
      if (e instanceof Fatal) {
        throw e;
      }
    }
    if (body) {
      return open(body, key, i, last, want);
    }
    postMessage({ type: "retry", wait, busy });
    await sleep(wait);
    wait = Math.min(wait * 2, 30000);
  }
}

onmessage = async (e) => {
  const { base, raw, meta, part } = e.data;
  let handle = null;
  try {
    const key = await crypto.subtle.importKey("raw", raw, "AES-GCM", false, ["decrypt"]);
    const root = await navigator.storage.getDirectory();
    const file = await root.getFileHandle(part, { create: true });
    try {
      handle = await file.createSyncAccessHandle();
    } catch (err) {
      throw notOpened(err);
    }
    // Older browsers made these return promises; awaiting works either way.
    const have = await handle.getSize();
    const next = have === meta.size && meta.size > 0 ? meta.chunks : Math.floor(have / meta.chunk_size);
    if (next < meta.chunks) {
      // A piece written only in part is fetched again whole.
      await handle.truncate(next * meta.chunk_size);
    }
    postMessage({ type: "progress", done: Math.min(next * meta.chunk_size, meta.size) });
    for (let i = next; i < meta.chunks; i++) {
      const plain = await fetchPiece(base, key, i, meta);
      await writeAll(handle, plain, i * meta.chunk_size);
      await handle.flush();
      postMessage({ type: "progress", done: i * meta.chunk_size + plain.byteLength });
    }
    await handle.close();
    handle = null;
    postMessage({ type: "done" });
  } catch (err) {
    if (handle) {
      try {
        await handle.close();
      } catch {
        // Closing is all that is left to do.
      }
    }
    postMessage({ type: "error", text: explain(err) });
  }
};
