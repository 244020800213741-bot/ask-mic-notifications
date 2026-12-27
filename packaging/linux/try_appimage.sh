#!/usr/bin/env bash
# Opens an AppImage as a person would, on a fresh Arch-based system (in a container, as root).
#
# Usage: try_appimage.sh FILE.AppImage OUT_DIR
#
# Each start says what the program wrote and, with the engine there, whether a page was drawn: the
# page itself asks for /drawn once it is on the screen.

set -uo pipefail

FILE="$1"
OUT="$2"
TRY="$(mktemp -d)"
chmod 755 "${TRY}"
say() { printf '\n=== %s\n' "$*"; }

grep PRETTY_NAME /etc/os-release
pacman -Syu --noconfirm >"${OUT}/pacman.log" 2>&1 || tail -n 20 "${OUT}/pacman.log"
pacman -S --noconfirm --needed xorg-server-xvfb imagemagick dbus python ttf-dejavu >>"${OUT}/pacman.log" 2>&1 \
  || tail -n 20 "${OUT}/pacman.log"
useradd -m person 2>/dev/null
install -m 0755 "${FILE}" "${TRY}/Gunwale.AppImage"
chown -R person "${TRY}"

installed() {
  for p in webkit2gtk-4.1 gtk3 libsoup3 glib-networking gst-plugins-good gst-libav fuse2 fuse3 bubblewrap; do
    printf '%s ' "$(pacman -Q "$p" 2>/dev/null || echo "($p: no)")"
  done
  echo
}

# as_person SECONDS NAME COMMAND...: the end of what it wrote, and how it ended.
as_person() {
  local limit="$1" name="$2"
  shift 2
  runuser -u person -- env HOME=/home/person XDG_RUNTIME_DIR="${TRY}" DISPLAY="${DISPLAY:-}" \
    timeout --kill-after=5 "${limit}" "$@" >"${OUT}/${name}.log" 2>&1
  echo "${name}: ended with $? after at most ${limit} s"
  tail -n 25 "${OUT}/${name}.log" | cut -c1-300
}

say "Without the engine"
installed
"${TRY}/Gunwale.AppImage" --appimage-version 2>&1 | head -n 3
as_person 20 bare "${TRY}/Gunwale.AppImage" --version
as_person 40 bare-extracted env APPIMAGE_EXTRACT_AND_RUN=1 "${TRY}/Gunwale.AppImage" --version

say "What the program asks from the system"
(cd "${TRY}" && runuser -u person -- ./Gunwale.AppImage --appimage-extract >/dev/null 2>&1)
ldd "${TRY}/squashfs-root/usr/bin/gunwale" 2>&1 | grep -i "not found" | sort -u

say "With the engine"
pacman -S --noconfirm --needed webkit2gtk-4.1 >>"${OUT}/pacman.log" 2>&1 || tail -n 20 "${OUT}/pacman.log"
installed
ldd "${TRY}/squashfs-root/usr/bin/gunwale" 2>&1 | grep -i "not found" | sort -u
as_person 20 version env APPIMAGE_EXTRACT_AND_RUN=1 "${TRY}/Gunwale.AppImage" --version

cat >"${TRY}/server.py" <<'PY'
import http.server, sys
PAGE = b"""<!doctype html><title>Sail</title><body style="margin:0;background:#ff00ff"><h1>Sail</h1>
<script>requestAnimationFrame(() => requestAnimationFrame(() => fetch('/drawn')))</script>"""
class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200); self.send_header("Content-Type", "text/html"); self.send_header("Content-Length", str(len(PAGE)))
        self.end_headers(); self.wfile.write(PAGE)
    def log_message(self, form, *args): print(self.path, self.headers.get("User-Agent"), flush=True)
http.server.ThreadingHTTPServer(("127.0.0.1", 8000), Handler).serve_forever()
PY
python3 "${TRY}/server.py" >"${OUT}/server.log" 2>&1 &
Xvfb :99 -screen 0 1280x860x24 >/dev/null 2>&1 &
export DISPLAY=:99
sleep 2

# open_page NAME ADDRESS COMMAND...
open_page() {
  local name="$1" address="$2"
  shift 2
  local profile="${TRY}/profile-${name}"
  mkdir -p "${profile}/config"
  echo '{"onboardingCompleted":true,"language":"en","updates":{"autoCheck":false}}' >"${profile}/config/config.json"
  chown -R person "${profile}"
  : >"${OUT}/server.log"
  (sleep 25; import -window root "${OUT}/${name}.png") &
  as_person 32 "${name}" env MB_PROFILE_DIR="${profile}" RUST_LOG=gunwale=info "$@" "${TRY}/Gunwale.AppImage" "${address}"
  wait $! 2>/dev/null
  echo "${name}: the server was asked for: $(cut -d' ' -f1 "${OUT}/server.log" | sort | uniq -c | tr -s ' \n' ' ')"
  head -n 1 "${OUT}/server.log"
  python3 - "${profile}" <<'PY'
import glob, sqlite3, sys
for path in glob.glob(sys.argv[1] + "/**/storage.sqlite3", recursive=True):
    print("history:", sqlite3.connect(path).execute("SELECT url, title FROM history").fetchall())
PY
}

say "A page of this computer, mounted (as a double click does)"
open_page mounted http://127.0.0.1:8000/page
say "The same, extracted"
open_page extracted http://127.0.0.1:8000/page APPIMAGE_EXTRACT_AND_RUN=1
say "A page with HTTPS"
open_page https https://example.com/ APPIMAGE_EXTRACT_AND_RUN=1
exit 0
