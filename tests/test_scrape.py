"""The scrape job's rules with a fake fetcher (no network, no Scrapling needed)."""

from __future__ import annotations

import datetime as dt
import json
import sys
import tempfile
import unittest
from pathlib import Path

SCRAPE = Path(__file__).resolve().parents[1] / "scripts" / "scrape"
sys.path.insert(0, str(SCRAPE))

import scrape  # noqa: E402


class Sel(list):
    def get(self):
        return self[0] if self else None

    def getall(self):
        return list(self)


class FakePage:
    """css(selector) answers from a dict: a list of strings, or a list of dicts for item scopes."""

    def __init__(self, data: dict, status: int = 200) -> None:
        self.data = data
        self.status = status

    def css(self, selector: str):
        v = self.data.get(selector, [])
        if v and isinstance(v[0], dict):
            return [FakePage(d) for d in v]
        return Sel(v)


PUBLIC = lambda host: ["93.184.216.34"]  # noqa: E731


def allow_all(url):
    return 404, ""


class Clock:
    def __init__(self):
        self.t = 0.0
        self.slept = []

    def __call__(self):
        return self.t

    def sleep(self, s):
        self.slept.append(round(s, 3))
        self.t += s


NOW = lambda: dt.datetime(2026, 12, 20, 10, 0, tzinfo=dt.timezone.utc)  # noqa: E731


def recipe(**kw) -> scrape.Recipe:
    base = {"name": "t", "urls": ["https://shop.example/a"], "fields": {"title": "h1::text"}}
    base.update(kw)
    return scrape.Recipe.load(json.dumps(base))


def run(r, pages, robots=allow_all, cache=None, clock=None):
    calls = []
    clock = clock or Clock()

    def fetch(url):
        calls.append(url)
        page, html = pages[url]
        return page, html

    res = scrape.run(r, fetch=fetch, robots=scrape.Robots(robots), cache=cache, sleep=clock.sleep, clock=clock,
                     resolve=PUBLIC, now=NOW)
    return res, calls, clock


class RecipeTests(unittest.TestCase):
    def test_limits_cannot_be_loosened(self):
        r = recipe(delay_seconds=0.1, max_pages=10_000)
        self.assertEqual(r.delay_seconds, scrape.MIN_DELAY)
        self.assertEqual(r.max_pages, scrape.MAX_PAGES)

    def test_bad_recipes(self):
        for bad in ['[]', '{"urls": [], "fields": {"a": "b"}}', '{"urls": ["x"]}', '{"urls": ["x"], "fields": {"a": 1}}']:
            with self.assertRaises(scrape.RecipeError):
                scrape.Recipe.load(bad)

    def test_example_recipe_loads(self):
        r = scrape.Recipe.load(str(SCRAPE / "recipes" / "example.json"))
        self.assertEqual(r.item, ".quote")
        self.assertTrue(r.fields["tags"]["all"])


class AddressTests(unittest.TestCase):
    def test_only_public_web_addresses(self):
        self.assertIsNone(scrape.check_url("https://shop.example/a", PUBLIC))
        for url in ["file:///etc/passwd", "ftp://x.example/", "https://u:p@shop.example/", "http://localhost/",
                    "http://127.0.0.1/", "http://10.0.0.5/", "http://169.254.169.254/", "http://[::1]/",
                    "http://printer.local/"]:
            self.assertIsNotNone(scrape.check_url(url, PUBLIC), url)
        self.assertIsNotNone(scrape.check_url("https://inside.example/", lambda h: ["192.168.1.9"]))


class RunTests(unittest.TestCase):
    def test_one_row_per_page_and_per_item(self):
        pages = {
            "https://shop.example/a": (FakePage({"h1::text": ["  Kurta   set "]}), "<html>ok</html>"),
            "https://shop.example/list": (FakePage({".p": [{"h1::text": ["A"], "img::attr(src)": ["/a.jpg"]},
                                                          {"h1::text": ["B"], "img::attr(src)": []}]}), "<html></html>"),
        }
        res, _, _ = run(recipe(), pages)
        self.assertEqual(res.pages[0]["rows"], [{"title": "Kurta set"}])
        r2 = recipe(urls=["https://shop.example/list"], item=".p",
                    fields={"title": "h1::text", "img": "img::attr(src)"})
        res2, _, _ = run(r2, pages)
        self.assertEqual(res2.pages[0]["rows"], [{"title": "A", "img": "https://shop.example/a.jpg"},
                                                 {"title": "B", "img": None}])

    def test_waits_between_pages_of_one_site(self):
        urls = ["https://shop.example/1", "https://shop.example/2", "https://other.example/1"]
        pages = {u: (FakePage({"h1::text": ["x"]}), "<html></html>") for u in urls}
        res, calls, clock = run(recipe(urls=urls, delay_seconds=4), pages)
        self.assertEqual(calls, urls)
        self.assertEqual(clock.slept, [4.0])  # only between the two pages of shop.example

    def test_robots_txt_is_obeyed_and_a_failing_robots_closes_the_site(self):
        def robots(url):
            if url.startswith("https://shop.example"):
                return 200, "User-agent: *\nDisallow: /private\nCrawl-delay: 9\n"
            return 503, ""
        urls = ["https://shop.example/private/x", "https://shop.example/a", "https://shop.example/b",
                "https://down.example/a"]
        pages = {u: (FakePage({"h1::text": ["x"]}), "") for u in urls}
        res, calls, clock = run(recipe(urls=urls), pages, robots=robots)
        self.assertEqual(calls, ["https://shop.example/a", "https://shop.example/b"])
        self.assertEqual(clock.slept, [9.0])  # the site's Crawl-delay is longer than the recipe's
        reasons = {s["url"]: s["reason"] for s in res.skipped}
        self.assertIn("robots.txt", reasons["https://shop.example/private/x"])
        self.assertIn("robots.txt", reasons["https://down.example/a"])

    def test_a_refusal_or_captcha_stops_all_work_on_that_site(self):
        urls = ["https://shop.example/1", "https://shop.example/2", "https://ok.example/1",
                "https://cap.example/1", "https://cap.example/2"]
        pages = {
            "https://shop.example/1": (FakePage({}, status=403), "denied"),
            "https://shop.example/2": (FakePage({"h1::text": ["x"]}), ""),
            "https://ok.example/1": (FakePage({"h1::text": ["fine"]}), "<p>a page about robots</p>"),
            "https://cap.example/1": (FakePage({}), '<div class="g-recaptcha"></div>'),
            "https://cap.example/2": (FakePage({"h1::text": ["x"]}), ""),
        }
        res, calls, _ = run(recipe(urls=urls), pages)
        self.assertEqual(calls, ["https://shop.example/1", "https://ok.example/1", "https://cap.example/1"])
        self.assertEqual([b["host"] for b in res.blocked], ["shop.example", "cap.example"])
        self.assertEqual(res.blocked[0]["reason"], "HTTP 403")
        self.assertTrue(res.to_json()["stopped_on_block"])
        self.assertEqual(res.pages[0]["rows"], [{"title": "fine"}])

    def test_bot_check_pages_are_recognised(self):
        self.assertEqual(scrape.looks_blocked(429, ""), "HTTP 429")
        self.assertEqual(scrape.looks_blocked(200, "<title>Just a moment...</title>"), "bot check page")
        self.assertIsNone(scrape.looks_blocked(200, "<title>Robot vacuums</title><p>review</p>"))

    def test_a_page_is_fetched_once_a_day(self):
        with tempfile.TemporaryDirectory() as d:
            cache = scrape.Cache(Path(d), "2026-12-20")
            pages = {"https://shop.example/a": (FakePage({"h1::text": ["x"]}), "")}
            _, calls1, _ = run(recipe(), pages, cache=cache)
            res2, calls2, _ = run(recipe(), pages, cache=cache)
            self.assertEqual((len(calls1), len(calls2)), (1, 0))
            self.assertTrue(res2.pages[0]["from_cache"])

    def test_max_pages(self):
        urls = [f"https://shop.example/{i}" for i in range(4)]
        pages = {u: (FakePage({"h1::text": ["x"]}), "") for u in urls}
        res, calls, _ = run(recipe(urls=urls, max_pages=2), pages)
        self.assertEqual(len(calls), 2)
        self.assertEqual(len(res.skipped), 2)

    def test_main_refuses_a_bad_recipe_with_exit_2(self):
        with tempfile.TemporaryDirectory() as d:
            out = Path(d) / "out.json"
            code = scrape.main(["--recipe", '{"urls": "x"}', "--out", str(out)])
            self.assertEqual(code, 2)


if __name__ == "__main__":
    unittest.main()
