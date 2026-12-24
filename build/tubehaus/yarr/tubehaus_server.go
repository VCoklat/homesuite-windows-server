// Added by HomeSuite (build/tubehaus/patch_yarr.py): local addresses the reader may fetch (Redlib),
// an image proxy that shrinks pictures to save data, and the page's own files kept by the browser.
package server

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"image"
	"image/color"
	"image/draw"
	"image/jpeg"
	"io"
	"io/fs"
	"log"
	"net/http"
	"net/url"
	"os"
	"strconv"
	"strings"
	"sync"
	"time"

	_ "image/gif"
	_ "image/png"
)

// YARR_ALLOW_LOCAL: comma-separated host:port pairs on this PC or network that the reader may
// fetch even though they are internal, e.g. "localhost:8484,127.0.0.1:8484" for Redlib.
func allowedLocal(host string) bool {
	host = strings.ToLower(strings.TrimSpace(host))
	if host == "" {
		return false
	}
	for _, h := range strings.Split(os.Getenv("YARR_ALLOW_LOCAL"), ",") {
		if strings.ToLower(strings.TrimSpace(h)) == host {
			return true
		}
	}
	return false
}

var (
	assetsOnce sync.Once
	assetsHash string
)

// assetsVersion names the page's script and styles by their content. They change only with the
// program, so their address carries this and the browser keeps them; yarr sent them on every visit.
func (s *Server) assetsVersion() string {
	assetsOnce.Do(func() {
		h := sha256.New()
		if s.StaticFS != nil {
			for _, name := range []string{"bundle.js", "bundle.css"} {
				if b, err := fs.ReadFile(s.StaticFS, name); err == nil {
					h.Write(b)
				}
			}
		}
		assetsHash = hex.EncodeToString(h.Sum(nil))[:12]
	})
	return assetsHash
}

func (s *Server) keptStatic(next http.Handler) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Query().Get("v") == s.assetsVersion() {
			w.Header().Set("Cache-Control", "public, max-age=31536000, immutable")
		} else {
			w.Header().Set("Cache-Control", "max-age=86400") // the icons
		}
		next.ServeHTTP(w, r)
	}
}

const imgMaxBytes = 20 << 20

var imgClient = &http.Client{
	Timeout: 30 * time.Second,
	CheckRedirect: func(req *http.Request, via []*http.Request) error {
		if len(via) >= 5 {
			return http.ErrUseLastResponse
		}
		if isInternalFromURL(req.URL.String()) {
			return http.ErrUseLastResponse
		}
		return nil
	},
}

func envInt(name string, def, lo, hi int) int {
	if v, err := strconv.Atoi(os.Getenv(name)); err == nil && v >= lo && v <= hi {
		return v
	}
	return def
}

// GET /imgproxy?url=...  fetches an image and re-encodes it as a smaller JPEG
// (YARR_IMG_MAX_WIDTH, default 1000 px; YARR_IMG_QUALITY, default 60).
// Formats Go can't decode (WebP, AVIF, SVG) and pictures that would not get smaller pass through.
func (s *Server) handleImageProxy(w http.ResponseWriter, r *http.Request) {
	raw := r.URL.Query().Get("url")
	u, err := url.Parse(raw)
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" {
		w.WriteHeader(http.StatusBadRequest)
		return
	}
	if isInternalFromURL(raw) {
		log.Printf("imgproxy: refusing internal address %s", raw)
		w.WriteHeader(http.StatusForbidden)
		return
	}
	req, _ := http.NewRequest("GET", raw, nil)
	req.Header.Set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36")
	req.Header.Set("Accept", "image/jpeg,image/png,image/gif,image/*;q=0.8,*/*;q=0.5")
	res, err := imgClient.Do(req)
	if err != nil {
		w.WriteHeader(http.StatusBadGateway)
		return
	}
	defer res.Body.Close()
	if res.StatusCode != http.StatusOK {
		w.WriteHeader(http.StatusBadGateway)
		return
	}
	body, err := io.ReadAll(io.LimitReader(res.Body, imgMaxBytes+1))
	if err != nil || len(body) > imgMaxBytes {
		w.WriteHeader(http.StatusBadGateway)
		return
	}
	ctype := res.Header.Get("Content-Type")
	if !strings.HasPrefix(ctype, "image/") {
		ctype = http.DetectContentType(body)
		if !strings.HasPrefix(ctype, "image/") {
			w.WriteHeader(http.StatusUnsupportedMediaType)
			return
		}
	}

	out, outType := shrinkImage(body, envInt("YARR_IMG_MAX_WIDTH", 1000, 100, 4000), envInt("YARR_IMG_QUALITY", 60, 10, 95))
	if out == nil || len(out) >= len(body) {
		out, outType = body, ctype
	}
	if outType == "image/svg+xml" {
		// never let an SVG run as a document from this origin
		w.Header().Set("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; sandbox")
	}
	w.Header().Set("Content-Type", outType)
	// no Content-Length: yarr's gzip middleware may compress this answer
	w.Header().Set("Cache-Control", "private, max-age=604800")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Write(out)
}

func shrinkImage(data []byte, maxWidth, quality int) ([]byte, string) {
	cfg, format, err := image.DecodeConfig(bytes.NewReader(data))
	if err != nil || cfg.Width <= 0 || cfg.Height <= 0 || cfg.Width*cfg.Height > 40_000_000 {
		return nil, ""
	}
	if format == "gif" {
		return nil, "" // keep animations
	}
	src, _, err := image.Decode(bytes.NewReader(data))
	if err != nil {
		return nil, ""
	}
	b := src.Bounds()
	w, h := b.Dx(), b.Dy()
	if w > maxWidth {
		h = h * maxWidth / w
		w = maxWidth
		if h < 1 {
			h = 1
		}
	}
	// white background (JPEG has no transparency), then a box-filter downscale
	dst := image.NewRGBA(image.Rect(0, 0, w, h))
	draw.Draw(dst, dst.Bounds(), &image.Uniform{color.White}, image.Point{}, draw.Src)
	if w == b.Dx() && h == b.Dy() {
		draw.Draw(dst, dst.Bounds(), src, b.Min, draw.Over)
	} else {
		boxScale(dst, src)
	}
	var buf bytes.Buffer
	if err := jpeg.Encode(&buf, dst, &jpeg.Options{Quality: quality}); err != nil {
		return nil, ""
	}
	return buf.Bytes(), "image/jpeg"
}

func boxScale(dst *image.RGBA, src image.Image) {
	sb := src.Bounds()
	dw, dh := dst.Bounds().Dx(), dst.Bounds().Dy()
	sw, sh := sb.Dx(), sb.Dy()
	for y := 0; y < dh; y++ {
		y0 := sb.Min.Y + y*sh/dh
		y1 := sb.Min.Y + (y+1)*sh/dh
		if y1 <= y0 {
			y1 = y0 + 1
		}
		for x := 0; x < dw; x++ {
			x0 := sb.Min.X + x*sw/dw
			x1 := sb.Min.X + (x+1)*sw/dw
			if x1 <= x0 {
				x1 = x0 + 1
			}
			var r, g, bl, a, n uint64
			for yy := y0; yy < y1; yy++ {
				for xx := x0; xx < x1; xx++ {
					cr, cg, cb, ca := src.At(xx, yy).RGBA()
					r += uint64(cr)
					g += uint64(cg)
					bl += uint64(cb)
					a += uint64(ca)
					n++
				}
			}
			// composite the averaged (premultiplied) colour over white
			r, g, bl, a = r/n, g/n, bl/n, a/n
			inv := 0xffff - a
			dst.SetRGBA(x, y, color.RGBA{
				R: uint8((r + inv) >> 8),
				G: uint8((g + inv) >> 8),
				B: uint8((bl + inv) >> 8),
				A: 0xff,
			})
		}
	}
}
