// QuicFiles: keeps an open link page true to the link. When the link stops working while the page is open
// (its downloads used up, by this browser or someone else's; its time run out; stopped by the sender), the
// Download button gives way to a disabled one, and the page says why, as a fresh visit to the link would.
//
// It asks the link with HEAD, which neither counts nor fetches anything, every few seconds for ten minutes
// after the page opens, is clicked or comes back into view; once the link answers 410 (gone), it reads the
// reason from the link's own ended page.
"use strict";
(() => {
  const base = "/" + location.pathname.split("/")[1];
  const $ = (id) => document.getElementById(id);
  const EVERY = 3000;
  const WATCH = 10 * 60 * 1000;
  let until = 0;
  let why = null;
  let shown = false;
  let timer = null;

  function stop() {
    clearInterval(timer);
    timer = null;
  }

  // A download under way in this page finishes first: its own end says more than the link's.
  const busy = () => $("bar")?.hidden === false;

  async function reason() {
    try {
      const res = await fetch(base, { cache: "no-store", credentials: "same-origin" });
      const page = new DOMParser().parseFromString(await res.text(), "text/html");
      const title = page.getElementById("reason")?.textContent;
      if (title) {
        return { title, text: page.getElementById("why")?.textContent ?? "", icon: page.querySelector("svg.icon") };
      }
    } catch {
      // The ended page could not be read: the plain words below say enough.
    }
    return { title: "This link no longer works", text: "Ask the sender for a new one if you still need it.", icon: null };
  }

  function show() {
    shown = true;
    stop();
    for (const id of ["go", "dl"]) {
      const button = $(id);
      if (button) {
        button.hidden = true;
      }
    }
    $("gone").hidden = false;
    const box = $("ended");
    if (why.icon) {
      box.prepend(document.importNode(why.icon, true));
    }
    $("ended-reason").textContent = why.title;
    $("ended-why").textContent = why.text;
    box.hidden = false;
  }

  async function check() {
    if (shown) {
      return;
    }
    if (!why) {
      if (Date.now() > until) {
        stop(); // A click, or the page coming back into view, starts watching again.
        return;
      }
      let res;
      try {
        res = await fetch(base, { method: "HEAD", cache: "no-store", credentials: "same-origin" });
      } catch {
        return; // The sender is out of reach just now; a later check may get through.
      }
      if (res.status !== 410 || why) {
        return;
      }
      why = await reason();
    }
    if (!busy() && !shown) {
      show();
    }
  }

  // A check that fails changes nothing on the page; the next one tries again.
  function checkNow() {
    check().catch(() => {});
  }

  function watch() {
    if (shown) {
      return;
    }
    until = Date.now() + WATCH;
    timer ??= setInterval(checkNow, EVERY);
    checkNow();
  }

  watch();
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) {
      watch();
    }
  });
  document.addEventListener("click", watch);
})();
