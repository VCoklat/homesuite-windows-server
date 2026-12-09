#!/usr/bin/env python3
"""TubeHaus additions to yarr (the RSS reader), applied to its source at build time.

Settings menu (gear), each kept per browser:
  - Auto web view:       opening an article shows the web page itself, inline (on by default)
  - Auto full text:      opening an article loads the web page's text ("Read here", automatically)
  - Auto-hide sidebar:   the feed list closes after picking a feed or article; the ☰ button opens it
  - Compress images:     pictures go through /imgproxy, shrunk to a small JPEG to save data
Feed menu (…), per feed:
  - Article view:        Default / Text (the page's text) / Web (the page itself, inline)
Always:
  - feeds refresh every 10 minutes by default (Settings > Refresh to change it)
  - article titles link to the original page
  - lazy-loaded pictures (data-src) are shown instead of an empty gap
  - YARR_ALLOW_LOCAL lets the reader fetch Redlib on this PC (yarr refuses local addresses otherwise)

Like patch_server.py, each fix names the exact text it replaces and how often yarr has it, so a yarr
update that moved those lines fails the build loudly.
Usage: patch_yarr.py <yarr source folder>
"""
import os, shutil, sys

HERE = os.path.dirname(os.path.abspath(__file__))


def ls_get(key, default_on):
    test = '!== "0"' if default_on else '=== "1"'
    fallback = "true" if default_on else "false"
    return f'''(() => {{
        try {{
          return localStorage.getItem("{key}") {test};
        }} catch (e) {{
          return {fallback};
        }}
      }})()'''


def on_off(label, var):
    return f'''          <div class="c-dropdown-divider"></div>
          <header class="c-dropdown-header" role="heading" aria-level="2">
            {label}
          </header>
          <div class="d-flex">
            <button
              class="flex-fill c-dropdown-item text-center"
              :aria-pressed="{var}"
              :class="{{ active: {var} }}"
              @click.stop="{var} = true">
              On
            </button>
            <button
              class="flex-fill c-dropdown-item text-center"
              :aria-pressed="!{var}"
              :class="{{ active: !{var} }}"
              @click.stop="{var} = false">
              Off
            </button>
          </div>
'''


def ls_watch(var, key, extra=""):
    return f'''    {var}(v: boolean) {{
      try {{
        localStorage.setItem("{key}", v ? "1" : "0");
      }} catch (e) {{}}{extra}
    }},
'''


APP = os.path.join("src", "frontend", "js", "pages", "App.vue")

APP_FIXES = [
    # the three switches, in the settings menu under "Show first"
    ('''          <div class="c-dropdown-divider"></div>
          <header class="c-dropdown-header" role="heading" aria-level="2">
            {{ $t("subscriptions") }}
          </header>''',
     on_off("Auto web view", "autoWeb") + on_off("Auto full text", "autoFullText") + on_off("Auto-hide sidebar", "sidebarAuto")
     + on_off("Compress images", "compressImages") +
     '''          <div class="c-dropdown-divider"></div>
          <header class="c-dropdown-header" role="heading" aria-level="2">
            {{ $t("subscriptions") }}
          </header>''', 1),
    # their state
    ('''      itemSelectedReadability: "",''',
     '''      itemSelectedReadability: "",
      autoWeb: ''' + ls_get("yarr-auto-web", True) + ''',
      autoFullText: ''' + ls_get("yarr-auto-fulltext", False) + ''',
      sidebarAuto: ''' + ls_get("yarr-sidebar-auto", False) + ''',
      compressImages: ''' + ls_get("yarr-compress-images", True) + ''',
      feedListOpen: true,
      itemSelectedWeb: false,
      feedViews: (() => {
        try {
          return JSON.parse(localStorage.getItem("yarr-feed-view") || "{}") || {};
        } catch (e) {
          return {};
        }
      })() as Record<string, string>,''', 1),
    ('''    async itemSelected(newVal, oldVal) {''',
     ls_watch("autoWeb", "yarr-auto-web",
              "\n      if (v && this.itemSelectedDetails?.link) this.itemSelectedWeb = true;")
     + ls_watch("autoFullText", "yarr-auto-fulltext",
              "\n      if (v && this.itemSelectedDetails && !this.itemSelectedReadability) this.toggleReadability();")
     + ls_watch("sidebarAuto", "yarr-sidebar-auto", "\n      if (!v) this.feedListOpen = true;")
     + ls_watch("compressImages", "yarr-compress-images") +
     '''    async itemSelected(newVal, oldVal) {
      this.itemSelectedWeb = false;
      if (this.sidebarAuto && newVal !== null) this.feedListOpen = false;''', 1),
    ('''    async feedSelected(newVal, oldVal) {
      if (oldVal === undefined) return;''',
     '''    async feedSelected(newVal, oldVal) {
      if (newVal === null) this.feedListOpen = true;
      else if (this.sidebarAuto && oldVal !== undefined) this.feedListOpen = false;
      if (oldVal === undefined) return;''', 1),
    # the feed list hides itself; ☰ next to the search box brings it back
    # (an inline display, because Bootstrap's d-flex is !important and beats v-show)
    ('''      id="col-feed-list"
      class="vh-100 position-relative d-flex flex-column border-end flex-shrink-0"
      :style="{ width: feedListWidth + 'px' }">''',
     '''      id="col-feed-list"
      class="vh-100 position-relative d-flex flex-column border-end flex-shrink-0"
      :style="{
        width: feedListWidth + 'px',
        display: sidebarAuto && !feedListOpen ? 'none !important' : undefined,
      }">''', 1),
    ('''        <div class="c-search flex-grow-1">''',
     '''        <button
          class="c-button-pill d-none d-md-block"
          v-if="sidebarAuto"
          @click="feedListOpen = !feedListOpen"
          :aria-pressed="feedListOpen"
          title="Feeds">
          &#9776;
        </button>
        <div class="c-search flex-grow-1">''', 1),
    # load the page text as soon as an article opens
    ('''      this.itemSelectedDetails = item;
      const details = this.itemSelectedDetails;''',
     '''      this.itemSelectedDetails = item;
      // the feed's own view (feed menu "Article view"), else the global "Auto web view" (the page
      // itself, inline; on by default), else "Auto full text"
      const view = this.feedViewOf(item?.feed_id) || (this.autoWeb ? "web" : this.autoFullText ? "text" : "");
      if (item?.link && view === "text") this.toggleReadability();
      else if (item?.link && view === "web") this.itemSelectedWeb = true;
      const details = this.itemSelectedDetails;''', 1),
    # a slow page must not land on the next article
    ('''        this.itemSelectedReadability = data?.content || "";''',
     '''        if (this.itemSelectedDetails === item) this.itemSelectedReadability = data?.content || "";''', 1),
    # per feed: how its articles open (feed menu)
    ('''          <div class="c-dropdown-divider" v-if="current.feed.link || current.feed.feed_link"></div>''',
     '''          <div class="c-dropdown-divider" v-if="current.feed.link || current.feed.feed_link"></div>
          <header class="c-dropdown-header" role="heading" aria-level="2">Article view</header>
          <div class="d-flex">
            <button
              v-for="opt in [['', 'Default'], ['text', 'Text'], ['web', 'Web']]"
              class="flex-fill c-dropdown-item text-center"
              :aria-pressed="feedViewOf(current.feed.id) === opt[0]"
              :class="{ active: feedViewOf(current.feed.id) === opt[0] }"
              @click.stop="setFeedView(current.feed.id, opt[0])">
              {{ opt[1] }}
            </button>
          </div>
          <div class="c-dropdown-divider"></div>''', 1),
    # a button for the page itself, inline
    ('''          :title="$t('read_here')">
          <v-icon :class="{ 'is-loading': loading.readability }" name="book-open" />
        </button>''',
     '''          :title="$t('read_here')">
          <v-icon :class="{ 'is-loading': loading.readability }" name="book-open" />
        </button>
        <button
          class="c-button-pill"
          v-if="itemSelectedDetails.link"
          :aria-pressed="itemSelectedWeb"
          @click="itemSelectedWeb = !itemSelectedWeb"
          title="Inline webpage">
          &#127760;
        </button>''', 1),
    ('''      <div
        v-if="itemSelectedDetails"
        ref="content"''',
     '''      <div
        v-if="itemSelectedDetails && itemSelectedWeb"
        class="border-top px-3 py-1 small text-muted d-flex gap-2 align-items-center">
        <span class="flex-grow-1 text-truncate">Halaman kosong? Situsnya menolak ditampilkan di sini.</span>
        <a :href="pageUrl(itemSelectedDetails.link)" target="_blank" rel="noopener noreferrer"
          referrerpolicy="no-referrer">Buka di tab baru</a>
      </div>
      <iframe
        v-if="itemSelectedDetails && itemSelectedWeb"
        :key="itemSelectedDetails.id"
        :src="pageUrl(itemSelectedDetails.link)"
        class="border-top w-100 flex-grow-1"
        style="border: 0; min-height: 0"
        sandbox="allow-scripts allow-same-origin allow-popups allow-forms"
        referrerpolicy="no-referrer"></iframe>
      <div
        v-if="itemSelectedDetails && !itemSelectedWeb"
        ref="content"''', 1),
    # the title opens the original article
    ('''            <b>{{ itemSelectedDetails.title || $t("untitled") }}</b>''',
     '''            <a
              v-if="itemSelectedDetails.link"
              :href="pageUrl(itemSelectedDetails.link)"
              target="_blank"
              rel="noopener noreferrer"
              referrerpolicy="no-referrer"
              class="text-reset"
              title="Buka berita aslinya">
              <b>{{ itemSelectedDetails.title || $t("untitled") }}</b>
            </a>
            <b v-else>{{ itemSelectedDetails.title || $t("untitled") }}</b>''', 1),
    # links to this PC (localhost:8484 = Redlib) open at the address the reader was opened with,
    # so they work from a phone or another computer too
    ('''          class="c-button-pill"
          :href="itemSelectedDetails.link"''',
     '''          class="c-button-pill"
          :href="pageUrl(itemSelectedDetails.link)"''', 1),
    ('''            :href="current?.feed?.link"''',
     '''            :href="pageUrl(current?.feed?.link)"''', 1),
    # pictures through the shrinking proxy
    ('''                <img :src="media.url" loading="lazy" />''',
     '''                <img :src="imgUrl(media.url)" loading="lazy" />''', 1),
    ('''      if (this.itemSelectedReadability) return this.itemSelectedReadability;
      return this.itemSelectedDetails?.content || "";''',
     '''      if (this.itemSelectedReadability) return this.proxyImages(this.itemSelectedReadability);
      return this.proxyImages(this.itemSelectedDetails?.content || "");''', 1),
    ('''  methods: {''',
     '''  methods: {
    feedViewOf(id: any): string {
      return (id !== undefined && id !== null && this.feedViews[String(id)]) || "";
    },
    setFeedView(id: any, v: string) {
      const m = { ...this.feedViews };
      if (v) m[String(id)] = v;
      else delete m[String(id)];
      this.feedViews = m;
      try {
        localStorage.setItem("yarr-feed-view", JSON.stringify(m));
      } catch (e) {}
    },
    pageUrl(u: string): string {
      // localhost means "this PC" only on this PC; elsewhere use the address the reader was opened with
      const loop = /^(localhost|127\\.0\\.0\\.1|\\[::1\\])$/i;
      const here = window.location.hostname;
      if (!u || loop.test(here)) return u;
      try {
        const x = new URL(u, window.location.href);
        if (/^https?:$/.test(x.protocol) && loop.test(x.hostname)) {
          x.hostname = here;
          return x.toString();
        }
      } catch (e) {}
      return u;
    },
    imgUrl(u: string): string {
      // the proxy runs on this PC, so it can still fetch localhost pictures
      if (!this.compressImages || !/^https?:\\/\\//i.test(u || "")) return this.pageUrl(u);
      return "./imgproxy?url=" + encodeURIComponent(u);
    },
    proxyImages(html: string): string {
      if (!html) return html;
      const local = /\\/\\/(localhost|127\\.0\\.0\\.1|\\[::1\\])[:/]/i.test(html);
      if (!local && (!this.compressImages || html.indexOf("<img") < 0)) return html;
      const doc = new DOMParser().parseFromString(html, "text/html");
      doc.querySelectorAll("a[href]").forEach(a => a.setAttribute("href", this.pageUrl(a.getAttribute("href") || "")));
      if (this.compressImages) doc.querySelectorAll("picture source").forEach(s => s.remove());
      doc.querySelectorAll("img").forEach(img => {
        const src = img.getAttribute("src") || "";
        if (!/^https?:\\/\\//i.test(src)) return;
        const to = this.imgUrl(src);
        if (to === src) return;
        img.setAttribute("src", to);
        img.removeAttribute("srcset");
        img.removeAttribute("sizes");
      });
      return doc.body.innerHTML;
    },''', 1),
]

GO_FIXES = [
    # feeds refresh every 10 minutes unless the settings say otherwise (yarr: never)
    (os.path.join("src", "storage", "model", "model.go"),
     "\t\tRefreshRate:     0,", "\t\tRefreshRate:     10,", 1),
    (os.path.join("src", "server", "routes.go"),
     '''	mux.HandleFunc("/page", secure(s.handlePageCrawl))''',
     '''	mux.HandleFunc("/page", secure(s.handlePageCrawl))
	mux.HandleFunc("/imgproxy", secure(s.handleImageProxy))''', 1),
    # say why instead of an empty answer (the reader then showed a bare "failed")
    (os.path.join("src", "server", "routes.go"),
     '''		log.Printf("attempt to access internal IP %s from %s", url, r.RemoteAddr)
		return''',
     '''		log.Printf("attempt to access internal IP %s from %s", url, r.RemoteAddr)
		writeJSON(w, http.StatusOK, map[string]string{
			"content": "<p>yarr does not fetch pages on this network: " + template.HTMLEscapeString(url) +
				" (add it to YARR_ALLOW_LOCAL)</p>",
		})
		return''', 1),
    (os.path.join("src", "server", "util.go"),
     '''	host := parsedURL.Host
''',
     '''	host := parsedURL.Host
	if allowedLocal(host) {
		return false
	}
''', 1),
    (os.path.join("src", "content", "sanitizer", "sanitizer.go"),
     '''	var attrs []html.Attribute
	tagName := node.Data
''',
     '''	var attrs []html.Attribute
	tagName := node.Data
	if tagName == "img" {
		promoteLazyImage(node)
	}
''', 1),
]

NEW_FILES = [
    ("tubehaus_server.go", os.path.join("src", "server", "tubehaus_server.go")),
    ("tubehaus_lazy.go", os.path.join("src", "content", "sanitizer", "tubehaus_lazy.go")),
]


def patch(path, fixes):
    with open(path, encoding="utf-8", newline="") as f:
        src = f.read().replace("\r\n", "\n")
    for old, new, count in fixes:
        n = src.count(old)
        if n != count:
            sys.exit(f"{path}: expected {count} of {old.strip()[:70]!r}, found {n}; yarr changed, update build/patch_yarr.py")
        src = src.replace(old, new)
        print(f"patched in {os.path.basename(path)} - {old.strip().splitlines()[0][:60]}")
    with open(path, "w", encoding="utf-8", newline="") as f:
        f.write(src)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    root = sys.argv[1]
    patch(os.path.join(root, APP), APP_FIXES)
    by_file = {}
    for path, old, new, count in GO_FIXES:
        by_file.setdefault(path, []).append((old, new, count))
    for path, fixes in by_file.items():
        patch(os.path.join(root, path), fixes)
    for name, dest in NEW_FILES:
        shutil.copyfile(os.path.join(HERE, "yarr", name), os.path.join(root, dest))
        print(f"added {dest}")


if __name__ == "__main__":
    main()
