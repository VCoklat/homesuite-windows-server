// Added by HomeSuite (build/tubehaus/patch_yarr.py): what the reader has on top of yarr's own page.
// Everything here is kept per browser, under the same names as before yarr 3.0.
import { signal } from "@preact/signals";
import type { Signal } from "@preact/signals";
import { useEffect, useMemo, useRef } from "preact/hooks";
import Icon from "./components/Icon";
import Tooltip from "./components/Tooltip";

function stored(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function store(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {}
}

function kept(key: string, byDefault: boolean): Signal<boolean> & { key: string } {
  const v = stored(key);
  return Object.assign(signal(v === null ? byDefault : v === "1"), { key });
}

/** Opening an article shows the web page itself. */
export const autoWeb = kept("yarr-auto-web", true);
/** Opening an article loads the web page's text ("Read here"). */
export const autoFullText = kept("yarr-auto-fulltext", false);
/** The feed list closes after a feed or an article is picked. */
export const sidebarAuto = kept("yarr-sidebar-auto", false);
/** Pictures go through /imgproxy, shrunk to save data. */
export const compressImages = kept("yarr-compress-images", true);
export const feedListOpen = signal(true);

export type View = "" | "text" | "web";

function storedViews(): Record<string, View> {
  try {
    return JSON.parse(stored("yarr-feed-view") || "{}") || {};
  } catch {
    return {};
  }
}

const feedViews = signal<Record<string, View>>(storedViews());

function setFeedView(feedId: number, view: View) {
  const views = { ...feedViews.value };
  if (view) views[String(feedId)] = view;
  else delete views[String(feedId)];
  feedViews.value = views;
  store("yarr-feed-view", JSON.stringify(views));
}

/** How this feed's articles open: its own choice, else the settings'. */
export function viewOf(feedId: number): View {
  return (
    feedViews.value[String(feedId)] || (autoWeb.value ? "web" : autoFullText.value ? "text" : "")
  );
}

const LOOP = /^(localhost|127\.0\.0\.1|\[::1\])$/i;

/** localhost means "this PC" only on this PC: elsewhere the address the reader was opened with (Redlib's links). */
export function pageUrl<T extends string | undefined>(url: T): T {
  const here = window.location.hostname;
  if (!url || LOOP.test(here)) return url;
  try {
    const u = new URL(url, window.location.href);
    if (/^https?:$/.test(u.protocol) && LOOP.test(u.hostname)) {
      u.hostname = here;
      return u.toString() as T;
    }
  } catch {}
  return url;
}

export function imgUrl(url: string): string {
  // the proxy runs on the PC, so it can still fetch the PC's own pictures
  if (!compressImages.value || !/^https?:\/\//i.test(url || "")) return pageUrl(url);
  return "./imgproxy?url=" + encodeURIComponent(url);
}

function lighter(html: string): string {
  const local = /\/\/(localhost|127\.0\.0\.1|\[::1\])[:/]/i.test(html);
  if (!local && html.indexOf("<img") < 0) return html;
  const doc = new DOMParser().parseFromString(html, "text/html");
  doc.querySelectorAll("a[href]").forEach(a => {
    a.setAttribute("href", pageUrl(a.getAttribute("href") || ""));
  });
  if (compressImages.value) doc.querySelectorAll("picture source").forEach(s => s.remove());
  doc.querySelectorAll("img").forEach(img => {
    // fetched when scrolled near, not all at once
    img.setAttribute("loading", "lazy");
    const src = img.getAttribute("src") || "";
    if (!/^https?:\/\//i.test(src)) return;
    const to = imgUrl(src);
    if (to === src) return;
    img.setAttribute("src", to);
    img.removeAttribute("srcset");
    img.removeAttribute("sizes");
  });
  return doc.body.innerHTML;
}

/** The article's text with its pictures shrunk and fetched one by one. */
export function useLighter(html: string): string {
  const shrink = compressImages.value;
  return useMemo(() => lighter(html), [html, shrink]);
}

function OnOff({ label, value }: { label: string; value: Signal<boolean> & { key: string } }) {
  return (
    <>
      <div className="c-dropdown-divider" />
      <div className="c-dropdown-header" role="heading" aria-level={2}>
        {label}
      </div>
      <div className="d-flex">
        {[true, false].map(v => (
          <button
            type="button"
            key={String(v)}
            className="c-dropdown-item flex-fill text-center"
            aria-pressed={value.value === v}
            onClick={e => {
              e.stopPropagation();
              value.value = v;
              store(value.key, v ? "1" : "0");
            }}>
            {v ? "On" : "Off"}
          </button>
        ))}
      </div>
    </>
  );
}

/** The switches in the settings menu. */
export function Switches() {
  return (
    <>
      <OnOff label="Auto web view" value={autoWeb} />
      <OnOff label="Auto full text" value={autoFullText} />
      <OnOff label="Auto-hide sidebar" value={sidebarAuto} />
      <OnOff label="Compress images" value={compressImages} />
    </>
  );
}

const VIEWS: [View, string][] = [
  ["", "Default"],
  ["text", "Text"],
  ["web", "Web"],
];

/** In a feed's menu: how its articles open. */
export function FeedView({ feedId }: { feedId: number }) {
  const current = feedViews.value[String(feedId)] || "";
  return (
    <>
      <div className="c-dropdown-header" role="heading" aria-level={2}>
        Article view
      </div>
      <div className="d-flex">
        {VIEWS.map(([view, label]) => (
          <button
            type="button"
            key={view}
            className="c-dropdown-item flex-fill text-center"
            aria-pressed={current === view}
            onClick={e => {
              e.stopPropagation();
              setFeedView(feedId, view);
            }}>
            {label}
          </button>
        ))}
      </div>
      <div className="c-dropdown-divider" />
    </>
  );
}

/** The web page itself, in the article's place. */
export function WebPage({ link, inline }: { link: string; inline: boolean }) {
  const url = pageUrl(link);
  return (
    <div className={`hs-web ${inline ? "is-inline" : ""}`}>
      <div className="px-3 py-1 small text-muted d-flex gap-2 align-items-center">
        <span className="flex-grow-1 text-truncate">
          Halaman kosong? Situsnya menolak ditampilkan di sini.
        </span>
        <a
          className="flex-shrink-0"
          href={url}
          target="_blank"
          rel="noopener noreferrer"
          referrerPolicy="no-referrer">
          Buka di tab baru
        </a>
      </div>
      <iframe
        key={url}
        src={url}
        sandbox="allow-scripts allow-same-origin allow-popups allow-forms"
        referrerPolicy="no-referrer"
      />
    </div>
  );
}

/** "Auto-hide sidebar": the list goes once a feed or an article is picked, and is back when no feed is. */
export function useSidebar(feed: string | null, item: number | null) {
  const last = useRef({ feed, item });
  useEffect(() => {
    const before = last.current;
    last.current = { feed, item };
    if (feed === null) feedListOpen.value = true;
    else if (sidebarAuto.value && (feed !== before.feed || (item !== null && item !== before.item)))
      feedListOpen.value = false;
  }, [feed, item]);
  return sidebarAuto.value && !feedListOpen.value ? "hidden" : undefined;
}

/** Brings the feed list back, next to the search box. */
export function SidebarButton() {
  if (!sidebarAuto.value) return null;
  return (
    <Tooltip label="Feeds" className="hs-sidebar-button">
      <button
        type="button"
        className="c-button-pill"
        aria-label="Feeds"
        aria-pressed={feedListOpen.value}
        onClick={() => (feedListOpen.value = !feedListOpen.value)}>
        <Icon name="col2" />
      </button>
    </Tooltip>
  );
}
