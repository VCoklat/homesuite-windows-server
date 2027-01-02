#!/usr/bin/env python3
"""HomeSuite's additions to yarr (the RSS reader), applied to its source at build time.

Settings menu (the anchor), each kept per browser:
  - Auto web view:       opening an article shows the web page itself, inline (on by default)
  - Auto full text:      opening an article loads the web page's text ("Read here", automatically)
  - Auto-hide sidebar:   the feed list closes after picking a feed or article; a button opens it
  - Compress images:     pictures go through /imgproxy, shrunk to a small JPEG to save data
Feed menu (…), per feed:
  - Article view:        Default / Text (the page's text) / Web (the page itself, inline)
Always:
  - feeds refresh every 10 minutes by default (Settings > Refresh to change it)
  - article titles link to the original page
  - pictures in articles are fetched when scrolled near; lazy-loaded ones (data-src) are shown
    instead of an empty gap
  - the page's own files are kept by the browser until yarr changes (it sent them on every visit)
  - YARR_ALLOW_LOCAL lets the reader fetch Redlib on this PC (yarr refuses local addresses otherwise)

Most of it lives in files of its own (yarr/homesuite.tsx, homesuite.css, tubehaus_*.go); the changes
here hook them in. Like patch_server.py, each names the exact text it replaces and how often yarr has
it, so a yarr update that moved those lines fails the build loudly. Written for yarr 3 (Preact).
Usage: patch_yarr.py <yarr source folder>
"""
import os, shutil, sys

HERE = os.path.dirname(os.path.abspath(__file__))
JS = "src/assets/javascripts/"

FIXES = {
    # ---- the settings menu's switches
    JS + "components/DropdownApp.tsx": [
        ('import type { AppSettings, Layout, Theme } from "../models/settings";\n',
         'import type { AppSettings, Layout, Theme } from "../models/settings";\nimport { Switches } from "../homesuite";\n', 1),
        ('''      <div className="c-dropdown-divider" />
      <button
        type="button"
        className="c-dropdown-item w-100 text-start d-flex gap-1"
        onClick={onShowShortcuts}>
''', '''      <Switches />
      <div className="c-dropdown-divider" />
      <button
        type="button"
        className="c-dropdown-item w-100 text-start d-flex gap-1"
        onClick={onShowShortcuts}>
''', 1),
    ],
    # ---- a feed's menu: how its articles open
    JS + "components/DropdownItemList.tsx": [
        ('import Icon from "./Icon";\n', 'import Icon from "./Icon";\nimport { FeedView, pageUrl } from "../homesuite";\n', 1),
        ("              href={feed.link}\n", "              href={pageUrl(feed.link)}\n", 1),
        ('''          {(feed.link || feed.feed_link) && <div className="c-dropdown-divider" />}
''', '''          {(feed.link || feed.feed_link) && <div className="c-dropdown-divider" />}
          <FeedView feedId={feed.id} />
''', 1),
    ],
    # ---- the button that brings the feed list back
    JS + "components/ColumnItemList.tsx": [
        ('import { events } from "../pubsub";\n', 'import { events } from "../pubsub";\nimport { SidebarButton } from "../homesuite";\n', 1),
        ('''        <div className="c-search flex-grow-1">
''', '''        <SidebarButton />
        <div className="c-search flex-grow-1">
''', 1),
    ],
    JS + "pages/App.tsx": [
        ('import { events } from "../pubsub";\n', 'import { events } from "../pubsub";\nimport { pageUrl, useSidebar } from "../homesuite";\n', 1),
        ('      if (link) window.open(link, "_blank", "noopener,noreferrer");',
         '      if (link) window.open(pageUrl(link), "_blank", "noopener,noreferrer");', 1),
        ('''  return (
    <div className="d-flex" data-layout={layout} data-active={view}>
''', '''  const sidebar = useSidebar(settings.values.feed.value, itemList.selectedId.value);

  return (
    <div className="d-flex" data-layout={layout} data-active={view} data-sidebar={sidebar}>
''', 1),
    ],
    # ---- the article
    JS + "components/ColumnItemView.tsx": [
        ('import { events } from "../pubsub";\n',
         'import { events } from "../pubsub";\nimport { imgUrl, pageUrl, useLighter, viewOf, WebPage } from "../homesuite";\n', 1),
        ('''  const readabilityEnabled = useSignal(false);
''', '''  const readabilityEnabled = useSignal(false);
  // the web page itself instead of the feed's text
  const webView = useSignal(false);
  const view = item?.link ? viewOf(item.feed_id) : "";
''', 1),
        # how an article opens; at once also for the open one when the choice changes
        ('''    readabilityEnabled.value = false;
  }, [item?.id]);
''', '''    readabilityEnabled.value = view === "text";
    webView.value = view === "web";
  }, [item?.id, view]);
''', 1),
        ('''  const toggleReadability = useCallback(() => {
''', '''  const toggleReadability = useCallback(() => {
    webView.value = false;
''', 1),
        ('''  }, [show]);

  if (show === "none") return null;
''', '''  }, [show]);

  const web = webView.value && Boolean(item?.link);
  const html = useLighter(web ? "" : readabilityContent.value || item?.content || "");

  if (show === "none") return null;
''', 1),
        ('''  const contentImages = (item.media_links || []).filter(
''', '''  const contentImages = (web ? [] : item.media_links || []).filter(
''', 1),
        ('''  const htmlContent = readabilityContent.value || item.content || "";
''', '', 1),
        ("dangerouslySetInnerHTML={{ __html: htmlContent }}", "dangerouslySetInnerHTML={{ __html: html }}", 1),
        ("        href={item.link}\n", "        href={pageUrl(item.link)}\n", 2),
        ("                        <img src={media.url} loading=\"lazy\" />",
         "                        <img src={imgUrl(media.url)} loading=\"lazy\" />", 1),
        ('''              name="book-open"
            />
          </button>
        </Tooltip>
''', '''              name="book-open"
            />
          </button>
        </Tooltip>

        {item.link && (
          <Tooltip label="Inline webpage">
            <button
              type="button"
              className="c-button-pill"
              aria-label="Inline webpage"
              aria-pressed={webView.value}
              onClick={() => {
                webView.value = !webView.value;
                if (webView.value) {
                  readabilityEnabled.value = false;
                  readabilityContent.value = "";
                }
              }}>
              <Icon name="globe" />
            </button>
          </Tooltip>
        )}
''', 1),
        ('''      <div className="content-body">
        <div
          ref={contentRef}
''', '''      <div className="content-body">
        {web && <WebPage link={item.link} inline={show === "inline"} />}
        <div
          hidden={web}
          ref={contentRef}
''', 1),
        # the title opens the original article
        ('''              <b>{item.title || t("untitled")}</b>
''', '''              {item.link ? (
                <a
                  href={pageUrl(item.link)}
                  target="_blank"
                  rel="noopener noreferrer"
                  referrerPolicy="no-referrer"
                  className="text-reset"
                  title="Buka berita aslinya">
                  <b>{item.title || t("untitled")}</b>
                </a>
              ) : (
                <b>{item.title || t("untitled")}</b>
              )}
''', 1),
    ],
    "src/assets/stylesheets/app.css": [
        ('@import "variables.css";\n', '@import "variables.css";\n@import "homesuite.css";\n', 1),
    ],
    # ---- the page's own files, kept until they change
    "src/assets/templates/index.html": [
        ('href="./static/bundle.css"', 'href="./static/bundle.css?v={{ .assets }}"', 1),
        ('src="./static/bundle.js"', 'src="./static/bundle.js?v={{ .assets }}"', 1),
    ],
    # ---- the server
    # feeds refresh every 10 minutes unless the settings say otherwise (yarr: never)
    "src/storage/model/model.go": [
        ("\t\tRefreshRate:     0,", "\t\tRefreshRate:     10,", 1),
    ],
    "src/server/routes.go": [
        ('''		"requiresAuth":  requiresAuth,
''', '''		"requiresAuth":  requiresAuth,
		"assets":        s.assetsVersion(),
''', 1),
        ('''	mux.HandleFunc("/static/{path...}", http.StripPrefix("/static/", staticFS).ServeHTTP)
''', '''	mux.HandleFunc("/static/{path...}", s.keptStatic(http.StripPrefix("/static/", staticFS)))
''', 1),
        ('''	mux.HandleFunc("/api/items/{id}/crawl", secure(s.handleItemCrawl))
''', '''	mux.HandleFunc("/api/items/{id}/crawl", secure(s.handleItemCrawl))
	mux.HandleFunc("/imgproxy", secure(s.handleImageProxy))
''', 1),
        # say why instead of an empty answer (the reader then showed a bare "failed")
        ('''		log.Printf("attempt to access internal IP %s from %s", url, r.RemoteAddr)
		return
''', '''		log.Printf("attempt to access internal IP %s from %s", url, r.RemoteAddr)
		writeJSON(w, http.StatusOK, map[string]string{
			"content": "<p>yarr does not fetch pages on this network: " + template.HTMLEscapeString(url) +
				" (add it to YARR_ALLOW_LOCAL)</p>",
		})
		return
''', 1),
    ],
    "src/server/util.go": [
        ('''	host := parsedURL.Hostname()
''', '''	if allowedLocal(parsedURL.Host) {
		return false
	}

	host := parsedURL.Hostname()
''', 1),
    ],
    "src/content/sanitizer/sanitizer.go": [
        ('''	var attrs []html.Attribute
	tagName := node.Data
''', '''	var attrs []html.Attribute
	tagName := node.Data
	if tagName == "img" {
		promoteLazyImage(node)
	}
''', 1),
    ],
}

NEW_FILES = {
    "homesuite.tsx": JS + "homesuite.tsx",
    "homesuite.css": "src/assets/stylesheets/homesuite.css",
    "tubehaus_server.go": "src/server/tubehaus_server.go",
    "tubehaus_lazy.go": "src/content/sanitizer/tubehaus_lazy.go",
}


def main(root):
    for rel, fixes in FIXES.items():
        path = os.path.join(root, *rel.split("/"))
        with open(path, encoding="utf-8", newline="") as f:
            src = f.read().replace("\r\n", "\n")
        for old, new, count in fixes:
            n = src.count(old)
            if n != count:
                sys.exit(f"{rel}: expected {count} of {old.strip()[:70]!r}, found {n}; yarr changed, update build/tubehaus/patch_yarr.py")
            src = src.replace(old, new)
        with open(path, "w", encoding="utf-8", newline="") as f:
            f.write(src)
        print(f"{rel}: {len(fixes)} changes")
    for name, dest in NEW_FILES.items():
        shutil.copyfile(os.path.join(HERE, "yarr", name), os.path.join(root, *dest.split("/")))
        print(f"added {dest}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
