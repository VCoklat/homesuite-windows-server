// Added by TubeHaus Server for Windows (build/patch_yarr.py): many sites put the real picture in
// data-src (lazy loading) and a blank placeholder in src, which left big empty gaps in articles.
package sanitizer

import (
	"strings"

	"golang.org/x/net/html"
)

var lazySrcAttrs = []string{"data-src", "data-lazy-src", "data-original", "data-lazy", "data-url", "data-orig-file", "data-large-file"}
var lazySrcsetAttrs = []string{"data-srcset", "data-lazy-srcset"}

func promoteLazyImage(node *html.Node) {
	get := func(key string) (string, int) {
		for i, a := range node.Attr {
			if strings.ToLower(a.Key) == key {
				return strings.TrimSpace(a.Val), i
			}
		}
		return "", -1
	}
	lazy := ""
	for _, k := range lazySrcAttrs {
		if v, _ := get(k); v != "" && !strings.HasPrefix(v, "data:") {
			lazy = v
			break
		}
	}
	if lazy == "" {
		for _, k := range lazySrcsetAttrs {
			if v, _ := get(k); v != "" {
				// the last candidate is usually the largest; the proxy shrinks it anyway
				parts := strings.Split(v, ",")
				f := strings.Fields(strings.TrimSpace(parts[len(parts)-1]))
				if len(f) > 0 {
					lazy = f[0]
					break
				}
			}
		}
	}
	if lazy == "" {
		return
	}
	src, i := get("src")
	if i < 0 {
		node.Attr = append(node.Attr, html.Attribute{Key: "src", Val: lazy})
		return
	}
	low := strings.ToLower(src)
	if src == "" || strings.HasPrefix(low, "data:") || strings.Contains(low, "placeholder") ||
		strings.Contains(low, "lazy") || strings.Contains(low, "blank") || strings.HasSuffix(low, ".gif") ||
		strings.HasSuffix(low, ".svg") {
		node.Attr[i].Val = lazy
		// a srcset next to a placeholder is usually a placeholder too
		kept := node.Attr[:0]
		for _, a := range node.Attr {
			if strings.ToLower(a.Key) != "srcset" {
				kept = append(kept, a)
			}
		}
		node.Attr = kept
	}
}
