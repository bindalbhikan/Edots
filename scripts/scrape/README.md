# Scrape public pages (Scrapling)

A small Python job: `scripts/scrape/scrape.py`, run by `.github/workflows/edots-scrape.yml`
(`workflow_dispatch`, inputs `recipe` and `task_id`). Started by hand (Actions tab). The JSON result is the run's
`scrape-result` artifact (7 days).

- **Recipe:** `urls`, `fields` (`name: css selector`, Scrapling's `::text` and `::attr(x)`, or
  `{"css": ..., "all": true}` for every match), optional `item` (one row per match), `delay_seconds`, `max_pages`.
  A recipe is a file in `scripts/scrape/recipes/` (`example.json` reads the practice site quotes.toscrape.com) or
  the JSON itself as the input.
- **Result:** `pages` (url, status, fetched_at, from_cache, rows), `skipped` (url and why), `blocked` (site, url,
  why), `stopped_on_block`.
- **Rules (in the code, a recipe cannot loosen them):** public http / https pages only (no user name or password,
  no private or local address); robots.txt obeyed, and a site whose robots.txt fails with a server error is not
  scraped; at least 3 seconds between pages of one site, or the site's Crawl-delay if longer; at most 200 pages a
  run; a page fetched at most once a day (Actions cache); no cookies kept, no login; an honest user agent with
  Scrapling's stealth headers off, no browser fingerprint (`impersonate=None`), one try per page, no browser.
  HTTP 401 / 403 / 429 / 503 or a CAPTCHA / bot check page stops all work on that site; the run ends with exit
  code 3 and its summary says where it stopped.
- **Tests:** `tests/test_scrape.py` (a fake fetcher, no network), with the other tests.
