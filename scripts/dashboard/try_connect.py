"""Connect (docs/apps/portal-logins.md) tried in a real Chromium: the real add-on against a made-up Myntra on this computer
(scripts/dashboard/README.md). Nothing leaves the computer and no real login is used.

    python scripts/dashboard/try_connect.py page      the whole way on the page with sample data
    python scripts/dashboard/try_connect.py once      only the add-on: one sign-in
                                            twice     two in a row
                                            slow      the person takes 42 seconds
                                            never     the person closes the window
                                            unseen    they are in, but the login cannot be seen: it must say so
                                            other     another address asks: it must get no answer"""
import base64
import hashlib
import json
import shutil
import ssl
import sys
import tempfile
import threading
import time
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import NameOID
from patchright.sync_api import sync_playwright

PAGE = "http://localhost:5199"
ADDON = Path(__file__).resolve().parents[2] / "dashboard/web/public/connect"
KEY = base64.b64decode(json.loads((ADDON / "manifest.json").read_text(encoding="utf-8"))["key"])
ID = "".join(chr(ord("a") + int(c, 16)) for c in hashlib.sha256(KEY).hexdigest()[:32])     # how Chrome names an add-on
FACTS = {"open": "https://partners.myntrainfo.com/", "cookies": "https://partnersapi.myntrainfo.com/",
         "need": ["erp.at", "erp.rt", "session"],
         "who": {"from": "https://partners.myntrainfo.com", "url": "https://partnersapi.myntrainfo.com/api/boot/partners",
                 "headers": {"x-myntra-app-name": "partners", "x-requested-with": "XMLHttpRequest"},
                 "find": [r'"sellerId":\s*"?(\d+)', r'"partnerId":\s*"?(\d+)']}}
SEEN = {"isolated_context": False}          # chrome.runtime is only in the page's own world
HELLO = """id => new Promise(ok => { if (!window.chrome?.runtime?.sendMessage) return ok('no runtime');
  chrome.runtime.sendMessage(id, {do: 'hello'}, a => ok(a || chrome.runtime.lastError?.message)); })"""
SIGN_IN = """([id, facts]) => { window.said = []; const port = chrome.runtime.connect(id); window.port = port;
  port.onMessage.addListener(m => said.push(m)); port.onDisconnect.addListener(() => said.push({at: 'cut'}));
  port.postMessage({do: 'sign-in', portal: facts});
  setInterval(() => { try { port.postMessage({do: 'still here'}); } catch {} }, 20000); }"""


class Portal(BaseHTTPRequestHandler):
    """Signs the "person" in by itself after `after` seconds, with the kinds of cookies the real portal sets."""
    after = 2.0
    asked: list[str] = []

    def log_message(self, *args):
        pass

    def answer(self, status, body=b"", kind="text/html", extra=()):
        self.send_response(status)
        if origin := self.headers.get("Origin"):
            self.send_header("Access-Control-Allow-Origin", origin)
            self.send_header("Access-Control-Allow-Credentials", "true")
            self.send_header("Access-Control-Allow-Headers", "x-myntra-app-name, x-myntra-knuth, x-requested-with, accept")
        for name, value in extra:
            self.send_header(name, value)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_OPTIONS(self):
        self.answer(204)

    def do_POST(self):
        self.asked.append("sign-in")
        n = self.asked.count("sign-in")
        # the login without "Secure", as Myntra sets it: Chrome hides such a cookie from an add-on that may only read https
        self.answer(200, b"{}", "application/json", [("Set-Cookie", c) for c in (
            f"erp.at=AT{n}; Path=/; Max-Age=2592000; SameSite=Lax; HttpOnly", f"erp.rt=RT{n}; Path=/; Max-Age=2592000; SameSite=Lax; HttpOnly",
            f"session=S{n}; Path=/; Max-Age=2592000; SameSite=Lax; HttpOnly",
            "part=P; Path=/; Secure; HttpOnly; SameSite=None; Partitioned", "wide=W; Domain=myntrainfo.com; Path=/")])

    def do_GET(self):
        if self.headers["Host"].split(":")[0] in ("localhost", "127.0.0.1"):
            return self.answer(200, b"<title>eDots page</title>")
        cookies = self.headers.get("Cookie") or ""
        if self.path.startswith("/api/boot/partners"):
            signed = "erp.at=" in cookies
            self.asked.append(f"whose login: {'signed in' if signed else 'signed out'}")
            body = {"data": {"partners": [{"sellerId": 32207}]}} if signed else {}
            return self.answer(200 if signed else 401, json.dumps(body).encode(), "application/json")
        self.asked.append("page with an old login" if "wide=" in cookies else "page")
        self.answer(200, ("<title>Portal</title><button>LOGIN</button><script>setTimeout(() => fetch('https://partnersapi.myntrainfo.com"
                          f"/login', {{method: 'POST', credentials: 'include'}}), {int(self.after * 1000)})</script>").encode())


def certificate(folder: str) -> Path:
    key, now = ec.generate_private_key(ec.SECP256R1()), datetime.now(timezone.utc)
    name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "made-up portal")])
    cert = (x509.CertificateBuilder().subject_name(name).issuer_name(name).public_key(key.public_key())
            .serial_number(x509.random_serial_number()).not_valid_before(now - timedelta(days=1))
            .not_valid_after(now + timedelta(days=2)).sign(key, hashes.SHA256()))
    pem = Path(folder) / "portal.pem"
    pem.write_bytes(key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption())
                    + cert.public_bytes(serialization.Encoding.PEM))
    return pem


def serve(pem: Path | None = None) -> int:
    server = ThreadingHTTPServer(("127.0.0.1", 0), Portal)
    if pem:
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(pem)
        server.socket = tls.wrap_socket(server.socket, server_side=True)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server.server_address[1]


class Chrome:
    """Chromium with the add-on; closed and opened again it is the same person's browser."""
    def __init__(self, playwright, folder: str):
        self.open = lambda: playwright.chromium.launch_persistent_context(
            str(Path(folder) / "profile"), channel="chromium", headless=True, viewport={"width": 1366, "height": 900},
            args=[f"--disable-extensions-except={ADDON}", f"--load-extension={ADDON}", "--ignore-certificate-errors",
                  f"--host-resolver-rules=MAP *.myntrainfo.com:443 127.0.0.1:{portal}"])
        portal = serve(certificate(folder))
        self.now = self.open()

    def page(self):
        page = self.now.new_page()
        page.set_default_timeout(15000)
        return page

    def allow_private(self):
        """The switch "Allow in Incognito", which a person sets on the add-on's own page; then a fresh start."""
        page = self.page()
        page.goto(f"chrome://extensions/?id={ID}")
        page.evaluate("id => chrome.developerPrivate.updateExtensionConfiguration({extensionId: id, incognitoAccess: true})", ID, **SEEN)
        time.sleep(1)
        self.now.close()
        self.now = self.open()

    def addon(self):
        for _ in range(50):
            if self.now.service_workers:
                return self.now.service_workers[-1]
            time.sleep(.1)
        raise SystemExit("The add-on did not start.")

    def private_windows(self) -> list[int]:
        return self.addon().evaluate("chrome.windows.getAll().then(all => all.filter(w => w.incognito).map(w => w.id))")


def whole_way(chrome: Chrome, pictures: Path) -> bool:
    def look(name):
        page.wait_for_timeout(300)
        page.screenshot(path=str(pictures / f"{name}.png"))
    page = chrome.page()
    page.goto(PAGE + "/settings/connections", wait_until="networkidle")
    page.reload(wait_until="networkidle")
    page.get_by_role("button", name="Connect Myntra MAIN again").click()
    page.get_by_text("One switch is still off").wait_for()
    look("switch")
    print("asks for the one switch")
    chrome.allow_private()
    page = chrome.page()
    page.goto(PAGE + "/settings/connections", wait_until="networkidle")
    for _ in range(5):                      # the page may be there before the add-on is
        if page.evaluate("Boolean(window.chrome?.runtime?.sendMessage)", **SEEN):
            break
        page.wait_for_timeout(500)
        page.reload(wait_until="networkidle")
    began = time.time()
    page.get_by_role("button", name="Connect Myntra MAIN again").click()
    for name, text in (("waiting", "Waiting for you to sign in"), ("trying", "eDots tries the login"),
                       ("connected", "Myntra MAIN is connected")):
        page.get_by_text(text).wait_for(timeout=25000)
        print(f"{time.time() - began:.1f} s: {text}")
        look(name)
    left = chrome.private_windows()
    print("private windows left:", len(left), "| pictures:", pictures)
    return not left


def only_addon(chrome: Chrome, case: str) -> bool:
    here = serve()

    def hello(page, host="localhost"):
        page.goto(f"http://{host}:{here}/")
        for _ in range(20):
            said = page.evaluate(HELLO, ID, **SEEN)
            if isinstance(said, dict) or host != "localhost":
                return said
            time.sleep(.2)
            page.reload()
        return said
    page = chrome.page()
    before = hello(page)
    chrome.allow_private()
    page = chrome.page()
    after = hello(page)
    facts = {**FACTS, "need": [*FACTS["need"], "never.set"]} if case == "unseen" else FACTS
    print("before the switch:", before, "| after:", after)
    good = isinstance(before, dict) and not before["allowed"] and isinstance(after, dict) and after["allowed"]
    if case == "other":
        said = hello(page, "127.0.0.1")
        print("another address gets:", said)
        return good and not isinstance(said, dict)
    for _ in range(2 if case == "twice" else 1):
        began = time.time()
        page.evaluate(SIGN_IN, [ID, facts], **SEEN)
        closed, said = False, []
        while time.time() - began < Portal.after + 20 if case != "never" else time.time() - began < 20:
            said = page.evaluate("said", **SEEN)
            if said and said[-1]["at"] != "open":
                break
            if case == "never" and not closed and time.time() - began > 3:
                closed = True
                chrome.addon().evaluate("id => chrome.windows.remove(id)", chrome.private_windows()[0])
            time.sleep(.3)
        last = said[-1] if said else {}
        print(f"{time.time() - began:.1f} s: {last.get('at')}, seller {last.get('seller')},",
              "cookies", sorted(c["name"] for c in last.get("cookies", [])), last.get("why", ""))
        time.sleep(1.2)
        left = chrome.private_windows()
        print("private windows left:", len(left))
        good &= last.get("at") == {"never": "closed", "unseen": "failed"}.get(case, "in") and not left
    return good and "page with an old login" not in Portal.asked


def main() -> int:
    case = sys.argv[1] if len(sys.argv) == 2 else ""
    if case not in ("page", "once", "twice", "slow", "never", "unseen", "other"):
        print(__doc__)
        return 2
    Portal.after = {"page": 4.0, "slow": 42.0, "never": 10_000.0}.get(case, 2.0)
    folder = tempfile.mkdtemp(prefix="edots-connect-")
    pictures = Path(tempfile.gettempdir()) / "edots-connect-pictures"
    pictures.mkdir(exist_ok=True)
    try:
        with sync_playwright() as playwright:
            chrome = Chrome(playwright, folder)
            good = whole_way(chrome, pictures) if case == "page" else only_addon(chrome, case)
            chrome.now.close()
    finally:
        shutil.rmtree(folder, ignore_errors=True)
    print("the portal was asked:", Portal.asked)
    print(f"{case}: {'as it should be' if good else 'WRONG'}")
    return int(not good)


if __name__ == "__main__":
    raise SystemExit(main())
