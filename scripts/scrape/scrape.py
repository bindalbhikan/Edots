"""eDots scrape job: read public web pages with Scrapling and return what a recipe asks for, as JSON.

Runs as a GitHub Actions job (.github/workflows/edots-scrape.yml); eDots starts it through its `scrape` tool and
reads the JSON (scripts/scrape/README.md). Rules kept here, whatever the recipe says:

- public pages only: http / https, no user name or password in the address, no private or local address, no
  cookies kept between pages, no login;
- robots.txt is obeyed (a site whose robots.txt cannot be read because the server fails is not scraped);
- at most one request every few seconds per site (``delay_seconds``, never under 3, or the site's Crawl-delay if
  longer), at most ``max_pages`` pages a run (never over 200), each page fetched at most once a day (cache);
- an honest user agent, Scrapling's plain fetcher with its stealth headers off and no browser fingerprint;
- a refusal (HTTP 401, 403, 429, 503) or a CAPTCHA / bot check stops all work on that site: no retry, no way
  around it; the run reports it and ends with exit code 3.

Recipe (JSON)::

    {"name": "kurta-prices", "urls": ["https://example.com/a", ...],
     "item": ".product",                      # optional: one row per match; without it one row per page
     "fields": {"title": "h1::text", "price": ".price::text",
                "images": {"css": "img::attr(src)", "all": true}},
     "delay_seconds": 5, "max_pages": 50}

Usage: ``python scripts/scrape/scrape.py --recipe RECIPE.json --out OUT.json [--cache DIR]``. ``--recipe`` takes a
file path or the JSON itself.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import ipaddress
import json
import socket
import sys
import time
import urllib.error
import urllib.request
import urllib.robotparser
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable, Protocol
from urllib.parse import urljoin, urlsplit

USER_AGENT = "eDots-scrape/0.1 (+https://github.com/bindalbhikan/Ultron)"
MIN_DELAY = 3.0
MAX_PAGES = 200
REFUSAL_STATUSES = {401, 403, 429, 503}
EXIT_BLOCKED = 3
TITLE_MARKERS = ("just a moment", "attention required", "access denied", "are you a robot", "security check",
                 "captcha", "verify you are human", "bot check")
BODY_MARKERS = ("verify you are human", "verifying you are human", "are you a robot", "not a robot",
                "press and hold", "unusual traffic from your computer", "complete the security check",
                "please complete the captcha", "enable cookies and reload")
RAW_MARKERS = ("g-recaptcha", "h-captcha", "hcaptcha.com/1/api", "cf-challenge",
               "challenges.cloudflare.com/turnstile", "captcha-delivery.com", "/_incapsula_resource", "px-captcha")


class RecipeError(ValueError):
    """The recipe is not usable."""


class Page(Protocol):
    """What the job needs from a fetched page (Scrapling's response has it)."""

    status: int

    def css(self, selector: str) -> Any: ...


class Fetch(Protocol):
    def __call__(self, url: str) -> tuple[Page, str]: ...


@dataclass
class Recipe:
    name: str
    urls: list[str]
    fields: dict[str, dict[str, Any]]
    item: str | None = None
    delay_seconds: float = 5.0
    max_pages: int = 50

    @classmethod
    def load(cls, raw: str) -> "Recipe":
        text = raw
        if not raw.lstrip().startswith(("{", "[")):
            text = Path(raw).read_text(encoding="utf-8")
        try:
            data = json.loads(text)
        except json.JSONDecodeError as e:
            raise RecipeError(f"recipe is not JSON: {e}") from e
        if not isinstance(data, dict):
            raise RecipeError("recipe must be a JSON object")
        urls = data.get("urls")
        if not isinstance(urls, list) or not urls or not all(isinstance(u, str) for u in urls):
            raise RecipeError("recipe needs a non-empty list of urls")
        raw_fields = data.get("fields")
        if not isinstance(raw_fields, dict) or not raw_fields:
            raise RecipeError("recipe needs fields: {name: css selector}")
        fields: dict[str, dict[str, Any]] = {}
        for key, spec in raw_fields.items():
            if isinstance(spec, str):
                fields[key] = {"css": spec, "all": False}
            elif isinstance(spec, dict) and isinstance(spec.get("css"), str):
                fields[key] = {"css": spec["css"], "all": bool(spec.get("all", False))}
            else:
                raise RecipeError(f"field {key!r}: give a css selector or {{\"css\": ..., \"all\": true}}")
        item = data.get("item")
        if item is not None and not isinstance(item, str):
            raise RecipeError("item must be a css selector")
        delay = max(MIN_DELAY, float(data.get("delay_seconds", 5.0)))
        max_pages = max(1, min(MAX_PAGES, int(data.get("max_pages", 50))))
        name = str(data.get("name") or "scrape")
        return cls(name=name, urls=urls, fields=fields, item=item, delay_seconds=delay, max_pages=max_pages)


@dataclass
class Result:
    recipe: str
    started_at: str
    finished_at: str = ""
    pages: list[dict[str, Any]] = field(default_factory=list)
    blocked: list[dict[str, str]] = field(default_factory=list)
    skipped: list[dict[str, str]] = field(default_factory=list)

    def to_json(self) -> dict[str, Any]:
        return {
            "recipe": self.recipe,
            "started_at": self.started_at,
            "finished_at": self.finished_at,
            "stopped_on_block": bool(self.blocked),
            "pages": self.pages,
            "blocked": self.blocked,
            "skipped": self.skipped,
        }


def check_url(url: str, resolve: Callable[[str], list[str]] | None = None) -> str | None:
    """Why the address may not be read, or None when it may."""
    try:
        parts = urlsplit(url.strip())
    except ValueError:
        return "not a web address"
    if parts.scheme not in ("http", "https"):
        return f"only http and https pages, not {parts.scheme or 'no scheme'}"
    if parts.username or parts.password:
        return "an address with a user name or password"
    host = (parts.hostname or "").lower()
    if not host:
        return "no host"
    if host == "localhost" or host.endswith((".localhost", ".local", ".internal")):
        return f"{host} is a local address"
    try:
        addrs = [host] if _is_ip(host) else (resolve or _resolve)(host)
    except OSError:
        return f"{host} has no address"
    for a in addrs:
        ip = ipaddress.ip_address(a)
        if getattr(ip, "ipv4_mapped", None):
            ip = ip.ipv4_mapped  # type: ignore[union-attr]
        if not ip.is_global or ip.is_multicast:
            return f"{a} is not a public address"
    return None


def _is_ip(host: str) -> bool:
    try:
        ipaddress.ip_address(host)
        return True
    except ValueError:
        return False


def _resolve(host: str) -> list[str]:
    return sorted({info[4][0] for info in socket.getaddrinfo(host, None)})


def looks_blocked(status: int, html: str) -> str | None:
    """Why the answer is a refusal or bot check rather than the page, or None."""
    if status in REFUSAL_STATUSES:
        return f"HTTP {status}"
    low = html.lower()
    head = low.split("</title>", 1)[0][-300:] if "<title" in low else ""
    if any(m in head for m in TITLE_MARKERS):
        return "bot check page"
    if len(low) < 20_000 and any(m in low for m in BODY_MARKERS):
        return "bot check page"
    if any(m in low for m in RAW_MARKERS):
        return "CAPTCHA on the page"
    return None


class Robots:
    """robots.txt per site, read once each."""

    def __init__(self, read: Callable[[str], tuple[int, str]] | None = None) -> None:
        self._read = read or _read_robots
        self._cache: dict[str, urllib.robotparser.RobotFileParser | None] = {}

    def _parser(self, origin: str) -> urllib.robotparser.RobotFileParser | None:
        if origin not in self._cache:
            status, text = self._read(origin + "/robots.txt")
            rp = urllib.robotparser.RobotFileParser()
            if status >= 500 or status == 0:
                rp = None  # the server fails: treat the whole site as closed
            elif status >= 400:
                rp.parse([])  # no robots.txt: everything allowed
            else:
                rp.parse(text.splitlines())
            self._cache[origin] = rp
        return self._cache[origin]

    def allowed(self, url: str) -> bool:
        rp = self._parser(_origin(url))
        return rp is not None and rp.can_fetch(USER_AGENT, url)

    def crawl_delay(self, url: str) -> float:
        rp = self._parser(_origin(url))
        if rp is None:
            return 0.0
        d = rp.crawl_delay(USER_AGENT)
        return float(d) if d else 0.0


def _origin(url: str) -> str:
    p = urlsplit(url)
    return f"{p.scheme}://{p.netloc}"


def _read_robots(url: str) -> tuple[int, str]:
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    try:
        with urllib.request.urlopen(req, timeout=20) as resp:  # noqa: S310 (http/https checked by check_url)
            return resp.status, resp.read(500_000).decode("utf-8", "replace")
    except urllib.error.HTTPError as e:
        return e.code, ""
    except (urllib.error.URLError, OSError):
        return 0, ""


def scrapling_fetch(url: str) -> tuple[Page, str]:
    """One GET with Scrapling's plain fetcher: no stealth headers, no browser fingerprint, no retry, no cookies."""
    from scrapling.fetchers import Fetcher  # imported here: the tests run without Scrapling

    page = Fetcher.get(
        url,
        stealthy_headers=False,  # no made-up browser headers
        impersonate=None,  # no browser TLS fingerprint
        follow_redirects="safe",
        max_redirects=5,
        timeout=30,
        retries=1,  # one try: a refusal is never retried
        headers={"User-Agent": USER_AGENT, "Accept-Language": "en-IN,en;q=0.9"},
    )
    body = getattr(page, "body", b"")
    html = body.decode("utf-8", "replace") if isinstance(body, (bytes, bytearray)) else str(body or "")
    if not html:
        html = str(getattr(page, "html_content", "") or "")
    return page, html


def _first(sel: Any) -> Any:
    get = getattr(sel, "get", None)
    if callable(get):
        return get()
    return sel[0] if sel else None


def _all(sel: Any) -> list[Any]:
    getall = getattr(sel, "getall", None)
    if callable(getall):
        return list(getall())
    return list(sel or [])


def _clean(v: Any) -> Any:
    if isinstance(v, str):
        return " ".join(v.split())
    if v is None:
        return None
    return " ".join(str(v).split())


def extract_rows(page: Any, recipe: Recipe, base_url: str) -> list[dict[str, Any]]:
    """The recipe's fields from one page: one row, or one per ``item`` match."""
    scopes = list(page.css(recipe.item)) if recipe.item else [page]
    rows = []
    for scope in scopes:
        row: dict[str, Any] = {}
        for key, spec in recipe.fields.items():
            sel = scope.css(spec["css"])
            if spec["all"]:
                vals = [_clean(v) for v in _all(sel)]
                vals = [v for v in vals if v]
                if spec["css"].endswith(("::attr(href)", "::attr(src)")):
                    vals = [urljoin(base_url, v) for v in vals]
                row[key] = vals
            else:
                v = _clean(_first(sel))
                if v and spec["css"].endswith(("::attr(href)", "::attr(src)")):
                    v = urljoin(base_url, v)
                row[key] = v
        rows.append(row)
    return rows


class Cache:
    """One JSON file per address per day, so a page is fetched at most once a day."""

    def __init__(self, folder: Path | None, today: str) -> None:
        self.folder = folder
        self.today = today

    def _path(self, url: str) -> Path | None:
        if not self.folder:
            return None
        return self.folder / f"{self.today}-{hashlib.sha256(url.encode()).hexdigest()[:24]}.json"

    def get(self, url: str) -> dict[str, Any] | None:
        p = self._path(url)
        if p and p.exists():
            return json.loads(p.read_text(encoding="utf-8"))
        return None

    def put(self, url: str, page: dict[str, Any]) -> None:
        p = self._path(url)
        if p:
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(json.dumps(page, ensure_ascii=False), encoding="utf-8")


def run(
    recipe: Recipe,
    fetch: Fetch = scrapling_fetch,
    robots: Robots | None = None,
    cache: Cache | None = None,
    sleep: Callable[[float], None] = time.sleep,
    clock: Callable[[], float] = time.monotonic,
    resolve: Callable[[str], list[str]] | None = None,
    now: Callable[[], dt.datetime] = lambda: dt.datetime.now(dt.timezone.utc),
) -> Result:
    robots = robots or Robots()
    cache = cache or Cache(None, now().date().isoformat())
    result = Result(recipe=recipe.name, started_at=now().isoformat(timespec="seconds"))
    blocked_hosts: set[str] = set()
    last_hit: dict[str, float] = {}
    fetched = 0
    seen: set[str] = set()
    for url in recipe.urls:
        url = url.strip()
        if url in seen:
            continue
        seen.add(url)
        host = (urlsplit(url).hostname or "").lower()
        why = check_url(url, resolve)
        if why:
            result.skipped.append({"url": url, "reason": why})
            continue
        if host in blocked_hosts:
            result.skipped.append({"url": url, "reason": "the site refused earlier in this run"})
            continue
        cached = cache.get(url)
        if cached is not None:
            result.pages.append({**cached, "from_cache": True})
            continue
        if fetched >= recipe.max_pages:
            result.skipped.append({"url": url, "reason": f"max_pages ({recipe.max_pages}) reached"})
            continue
        if not robots.allowed(url):
            result.skipped.append({"url": url, "reason": "robots.txt does not allow it (or cannot be read)"})
            continue
        delay = max(recipe.delay_seconds, robots.crawl_delay(url))
        if host in last_hit:
            wait = last_hit[host] + delay - clock()
            if wait > 0:
                sleep(wait)
        last_hit[host] = clock()
        fetched += 1
        try:
            page, html = fetch(url)
        except Exception as e:  # noqa: BLE001 (a failed fetch is reported, the run goes on)
            result.skipped.append({"url": url, "reason": f"fetch failed: {type(e).__name__}"})
            continue
        status = int(getattr(page, "status", 0) or 0)
        block = looks_blocked(status, html)
        if block:
            blocked_hosts.add(host)
            result.blocked.append({"host": host, "url": url, "reason": block})
            continue
        if status >= 400:
            result.skipped.append({"url": url, "reason": f"HTTP {status}"})
            continue
        entry = {
            "url": url,
            "status": status,
            "fetched_at": now().isoformat(timespec="seconds"),
            "rows": extract_rows(page, recipe, url),
        }
        cache.put(url, entry)
        result.pages.append({**entry, "from_cache": False})
    result.finished_at = now().isoformat(timespec="seconds")
    return result


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="eDots scrape job: public pages to JSON with Scrapling")
    ap.add_argument("--recipe", required=True, help="recipe file path or the JSON itself")
    ap.add_argument("--out", required=True, help="where to write the JSON result")
    ap.add_argument("--cache", default="", help="cache folder (a page is fetched at most once a day)")
    args = ap.parse_args(argv)
    try:
        recipe = Recipe.load(args.recipe)
    except (RecipeError, OSError, ValueError) as e:
        print(f"recipe error: {e}", file=sys.stderr)
        return 2
    cache = Cache(Path(args.cache) if args.cache else None, dt.datetime.now(dt.timezone.utc).date().isoformat())
    result = run(recipe, cache=cache)
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(result.to_json(), ensure_ascii=False, indent=2), encoding="utf-8")
    rows = sum(len(p["rows"]) for p in result.pages)
    print(f"{recipe.name}: {len(result.pages)} pages, {rows} rows, {len(result.skipped)} skipped, "
          f"{len(result.blocked)} sites refused")
    for b in result.blocked:
        print(f"STOPPED at {b['host']}: {b['reason']} (no retry, no way around it)")
    return EXIT_BLOCKED if result.blocked else 0


if __name__ == "__main__":
    sys.exit(main())
