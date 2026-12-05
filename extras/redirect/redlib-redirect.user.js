// ==UserScript==
// @name         Reddit -> Redlib (lokal)
// @namespace    redlib-windows
// @version      1.0
// @description  Alihkan otomatis setiap link Reddit ke Redlib di PC ini.
// @match        *://reddit.com/*
// @match        *://*.reddit.com/*
// @match        *://redd.it/*
// @match        *://i.redd.it/*
// @exclude      *://*.reddit.com/login*
// @exclude      *://*.reddit.com/settings*
// @run-at       document-start
// @grant        none
// ==/UserScript==

(function () {
  // Ganti bila Redlib dijalankan di PC/port lain, misalnya "http://192.168.1.10:8484".
  const REDLIB = "http://localhost:8484";

  const u = new URL(location.href);
  let path = u.pathname + u.search + u.hash;

  if (u.hostname === "i.redd.it") {
    path = "/img" + u.pathname;                     // gambar langsung
  } else if (u.hostname === "redd.it") {
    path = u.pathname;                              // link pendek redd.it/<id>
  } else if (u.pathname === "/media" && u.searchParams.get("url")) {
    const m = u.searchParams.get("url").match(/^https?:\/\/i\.redd\.it\/(.+)$/);
    if (m) path = "/img/" + m[1];                   // reddit.com/media?url=https://i.redd.it/...
  }

  location.replace(REDLIB + path);
})();
