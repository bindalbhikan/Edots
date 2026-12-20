"""Write the Python code's own answers for the Rust parity tests (rust/fixtures/golden/*.json).

    python rust/tools/golden.py          (from the repo root, with Ultron installed: pip install -e ".[workings]")

Every case runs the production Python function (ultron.portals.omsguru, ultron.integrations.telegram,
ultron.workings.core.xlsx, ultron.core.sql, the AJIO TAT, morning
and Flipkart TAT runs, the business report's payment recon and P&L, the portal sale, the daily sale, the work schedule, the Flipkart listing file and calculator) on a made-up input: the OMSGuru pages in rust/fixtures/omsguru/, the
rest written below. The Rust tests read the same inputs and must give the same answers. CI (.github/workflows/rust.yml)
runs this again and fails when a file changes: Python changed, so the Rust port must follow (or the case is wrong).
"""
from __future__ import annotations

import json
import sys
from datetime import datetime
from pathlib import Path

RUST = Path(__file__).resolve().parents[1]
PAGES = RUST / "fixtures" / "omsguru"
OUT = RUST / "fixtures" / "golden"


def page(name: str) -> str:
    return (PAGES / name).read_text(encoding="utf-8")


class Answer:
    """What a stubbed OMSGuru request answers: a fixture page."""

    def __init__(self, text: str, url: str = "https://client.omsguru.com/x", status: int = 200):
        self.text, self.url, self.status_code, self.content = text, url, status, text.encode()


def client(pages: dict[str, str], post: str = ""):
    """An OmsGuruClient whose GETs answer `pages` (URL without query -> fixture text, "" for an empty page) and whose
    one POST answers `post`; nothing goes on the network."""
    from ultron.portals.omsguru import OmsGuruClient
    c = OmsGuruClient("someone@example.com", "x", delay=0)
    c.get = lambda url, **kw: Answer(pages.get(url.split("?")[0], "<html></html>"))
    c.s.post = lambda url, **kw: Answer(post)
    return c


def error_of(call):
    try:
        return call()
    except Exception as exc:  # noqa: BLE001 - the answer is that it fails
        return {"error": type(exc).__name__}


def omsguru() -> dict:
    from ultron.portals import omsguru as o
    base = o.BASE_URL
    out: dict = {"order_pages": {}}
    for name, oid in [("order_shipped.html", "7001"), ("order_pending.html", "7002"), ("order_bare.html", "7003"),
                      ("login_page.html", "7004")]:
        def one(name=name, oid=oid):
            items, hist = o.parse_order_page(page(name), oid)
            return {"orders": items, "history": hist}
        out["order_pages"][name] = error_of(one)
    window = client({f"{base}/orders": page("list_page.html"), f"{base}/orders/index/page:2": page("list_last_page.html")})
    out["list_window"] = list(window._list_window(datetime(2026, 12, 1), datetime(2026, 12, 8), ["21"]).items())
    out["list_no_warehouse"] = error_of(lambda: client({f"{base}/orders": page("list_no_warehouse.html")})
                                        ._list_window(datetime(2026, 12, 1), datetime(2026, 12, 2), []))
    out["records"] = {n: o._records(o.parse(page(n))) for n in ("list_page.html", "unmanaged.html", "order_bare.html")}
    out["sla_column"] = error_of(lambda: o.sla_column(o.parse(page("list_page.html"))))
    out["warehouses"] = {n: client({f"{base}/orders": page(n)}).warehouses()
                         for n in ("list_no_warehouse.html", "warehouses_fallback.html", "order_bare.html")}
    out["channels_every"] = client({f"{base}/channel_companies/index/4": page("channels.html")}).channels(every=True)
    out["channels_active"] = client({f"{base}/channel_companies/index/4": page("channels.html")}).channels()
    out["channels_first_tab"] = client({f"{base}/channel_companies": page("channels_first_tab.html")}).channels(every=True)
    out["failed_listings"] = client({f"{base}/channel_listings/index/2": page("failed.html")}).failed_listings()
    out["unmanaged_listings"] = client({f"{base}/channel_listings/index/0": page("unmanaged.html")}).unmanaged_listings()
    edit = f"{base}/channel_companies/edit/21"
    out["push"] = {"ok": client({edit: page("push_before.html")}, page("push_after.html")).push_inventory("21"),
                   "error": error_of(lambda: client({edit: page("push_before.html")}, page("push_after_error.html"))
                                     .push_inventory("21"))}
    hits = (PAGES / "search_awb.json").read_text(encoding="utf-8")
    search = client({f"{base}/orders/general_search": hits})
    out["search"] = {"AWB": search.search("AWB123", "AWB"), "ORDER": search.search("AWB123", "ORDER"),
                     "empty": client({f"{base}/orders/general_search": "  "}).search("x"),
                     "not_json": error_of(lambda: client({f"{base}/orders/general_search": "<html>"}).search("x"))}
    out["order_filter"] = [o.OmsGuruClient.order_filter(datetime(2026, 12, 1), datetime(2026, 12, 8, 13, 30), ["12", "34"]),
                           o.OmsGuruClient.order_filter(datetime(2026, 1, 9, 0, 5), datetime(2026, 1, 9, 12, 0))]
    texts = ["Shipped", "x Cancelled Return Received - RTO y", "Return Received - RTV", "NewDelhi", "is New.",
             "Partial Cancelled Return Received", "Cancel Init today", "Cancelled Before Shipping", "Delivered!", ""]
    out["item_status"] = {t: o.item_status(t) for t in texts}
    return out


def core() -> dict:
    from ultron.integrations.telegram import _plain, esc, split_html
    from ultron.workings.core.xlsx import sheet_name
    long_line = "word &amp; <b>bold</b> " * 40
    cases = [("<pre>aaaa\nbbbb\ncccc</pre>", 16), ("short", 4000), ("<b>" + "x" * 50 + "\nline two</b>\nthree", 30),
             (long_line, 100), ("<a href='u'>link</a>\n" * 30, 120), ("é ü 漢字 " * 50, 64),
             ("<i>open\n" + "y" * 20 + "\n</i>end", 24), ("a&lt;b&gt;c " * 30, 50)]
    taken: set[str] = set()
    names = []
    for n in ["Orders", "orders", "ORDERS", "a/b*c?d:e[f]g\\h", "", "x" * 40, "x" * 40, "Sheet"]:
        name = sheet_name(n, taken)
        taken.add(name)
        names.append([n, name])
    return {"split_html": [[t, limit, split_html(t, limit)] for t, limit in cases], "sheet_names": names,
            "plain": {t: _plain(t) for t in ["<b>a &amp; b</b>", "&#39;q&#x27; &lt;t&gt;", "no tags"]},
            "esc": {t: esc(t) for t in ["a<b>&'\"", "plain"]}}


def sql() -> dict:
    from ultron.core.sql import QueryRefused, check
    tables = {"orders", "returns"}
    queries = [
        "SELECT * FROM orders", "select a, b from orders o join returns r on o.id = r.id where a > 1;",
        "WITH x AS (SELECT * FROM orders) SELECT * FROM x, returns", "WITH x (a, b) AS (SELECT 1, 2) SELECT * FROM x",
        "SELECT EXTRACT(YEAR FROM d) FROM orders", "SELECT * FROM (SELECT * FROM orders) t",
        "SELECT * FROM orders WHERE note = 'it''s'", "SELECT \"a\"\"b\" FROM `orders`", "SELECT 1.5e3, .5 FROM orders",
        "SELECT * FROM orders -- comment\n", "SELECT /* c */ * FROM orders", "SELECT * FROM orders UNION SELECT * FROM returns",
        "SELECT * FROM read_csv('.env')", "SELECT * FROM '.env'", "SELECT * FROM secrets", "SELECT * FROM main.orders",
        "SELECT 1; SELECT * FROM orders", "DELETE FROM orders", "SELECT * FROM orders WHERE x = 'a\\'b'",
        "SELECT scan_parquet('x')", "SELECT * FROM", "SELECT * FROM orders o, \"read_csv\"('x')", "SELECT $1 FROM orders",
        "SELECT * FROM orders /* open", "SELECT 'open FROM orders", "SELECT (1 FROM orders", "SELECT * FROM orders)",
        "select * from ORDERS", "SELECT SUBSTRING(s FROM 1 FOR 2) FROM orders", "SELECT * FROM (orders JOIN returns ON 1=1)",
        "SELECT * FROM orders, (VALUES (1)) v", "SELECT * FROM orders # x", "", ";", "WITH",
    ]
    out = []
    for q in queries:
        try:
            out.append([q, check(q, tables)])
        except QueryRefused:
            out.append([q, None])
    return {"tables": sorted(tables), "queries": out}


def ajio_tat() -> dict:
    """A whole AJIO TAT run on made-up orders: its shadow bundle (rust/tools/golden_ajio_tat.py)."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from golden_ajio_tat import run
    return run()


def ajio_tat_outputs() -> dict:
    """What the whole AJIO TAT run sends besides its bundle (the scorecard, the dashboard, the pickup pending and ticket
    messages, the form's lines) on the golden run's master; its master workbook goes to ajio_tat_book.json
    (rust/tools/golden_ajio_tat.py `outputs`)."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from golden_ajio_tat import outputs
    out = outputs()
    (OUT / "ajio_tat_book.json").write_text(json.dumps(out.pop("book"), indent=1) + "\n", encoding="utf-8")
    return out


def morning() -> dict:
    """Three whole morning-report runs (busy, quiet, failing sources): their shadow bundles (rust/tools/golden_sales.py)."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from golden_sales import morning as cases
    return cases()


def morning_run() -> dict:
    """Four whole morning-report runs with only the outside services faked (OMSGuru lines, FBF, the partner portal's
    reports, the SJIT Drive folder), with their inputs (rust/tools/golden_sales.py): the whole Rust run's goldens."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from golden_sales import morning_run as cases
    return cases()


def flipkart_tat() -> dict:
    """A whole Flipkart TAT run on made-up orders: its shadow bundle (rust/tools/golden_sales.py)."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from golden_sales import flipkart_tat as case
    return case()


def business_report() -> dict:
    """The payment recon and P&L of three portals on made-up order lines: their shadow bundle
    (rust/tools/golden_business.py)."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from golden_business import run
    return run()


def portal_sale() -> dict:
    """The portal sale's counts, writes and Telegram report on made-up portal reports: its shadow bundle
    (rust/tools/golden_portal_sale.py)."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from golden_portal_sale import run
    return run()


def sale() -> dict:
    """The daily sale's OMSGuru, SJIT, RETURN, CANCEL, zero fill and Telegram rules on made-up sources: its shadow
    bundle (rust/tools/golden_sale.py)."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from golden_sale import run
    return run()


def flipkart_listing_file() -> dict:
    """The Flipkart listing file's rows and message on made-up listings: its shadow bundle
    (rust/tools/golden_flipkart_listing.py)."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from golden_flipkart_listing import run
    return run()


def flipkart_calc() -> dict:
    """The Flipkart calculator's slabs, tables and message on a made-up calculator: its shadow bundle, and the workbook
    the run wrote (rust/tools/golden_flipkart_calc.py)."""
    import base64
    import tempfile
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from golden_flipkart_calc import run
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        book = Path(tmp) / "Flipkart Calculator.xlsx"
        bundle = run(book=book)
        # the workbook as a fixture file of the Rust tests (an .xlsx is never committed: base64 in JSON)
        spec = {"files": [{"path": book.name, "b64": base64.b64encode(book.read_bytes()).decode("ascii")}]}
        (OUT / "flipkart_calc_book.json").write_text(json.dumps(spec, indent=1) + "\n", encoding="utf-8")
    return bundle


def flipkart_price() -> dict:
    """The Flipkart Final TP update's steps, sheets and message on a made-up Seller Hub: its shadow bundle
    (rust/tools/golden_flipkart_price.py)."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from golden_flipkart_price import run
    return run()


def flipkart_price_part() -> dict:
    """The same, a dry run of part 2 of 3 (no message: the report job sends it)."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from golden_flipkart_price import run_part
    return run_part()


def work_schedule() -> dict:
    """The work schedule's marks and colours on a made-up run history: its shadow bundle
    (rust/tools/golden_work_schedule.py)."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from golden_work_schedule import run
    return run()


def order_lines() -> dict:
    """The order list lines (ultron.portals.omsguru_orders._read_window, one page) of a made-up page, and the pages
    that stop the read (a channel link without an id, no SLA Date column)."""
    from ultron.portals import omsguru_orders as oo
    from ultron.portals.omsguru import BASE_URL
    start, end = datetime(2026, 12, 4), datetime(2026, 12, 6)

    def window(name: str):
        def one():
            lines, rows = oo._read_window(client({f"{BASE_URL}/orders": page(name)}), start, end, 1)
            return {"lines": lines, "rows": rows}
        return error_of(one)
    return {"page": window("order_lines.html"), "bad_channel": window("order_lines_bad_channel.html"),
            "no_sla": window("order_lines_no_sla.html")}


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    for name, make in [("omsguru", omsguru), ("core", core), ("sql", sql), ("ajio_tat", ajio_tat), ("morning", morning),
                       ("morning_run", morning_run),
    for name, make in [("omsguru", omsguru), ("core", core), ("sql", sql), ("ajio_tat", ajio_tat),
                       ("ajio_tat_outputs", ajio_tat_outputs), ("morning", morning),
                       ("flipkart_tat", flipkart_tat), ("business_report", business_report),
                       ("portal_sale", portal_sale), ("sale", sale),
                       ("work_schedule", work_schedule), ("flipkart_listing_file", flipkart_listing_file),
                       ("flipkart_calc", flipkart_calc), ("flipkart_price", flipkart_price),
                       ("flipkart_price_part", flipkart_price_part), ("order_lines", order_lines)]:
        text = json.dumps(make(), ensure_ascii=False, indent=1, default=str) + "\n"
        (OUT / f"{name}.json").write_text(text, encoding="utf-8")
        print(f"wrote {OUT / name}.json")
    # the other workings' shadow bundles (rust/tools/golden_shadow.py -> fixtures/golden/shadow/)
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from golden_shadow import main as shadow_goldens
    shadow_goldens([])
    # the portal clients' requests for the Rust clients' dry run (rust/tools/golden_wire.py -> fixtures/golden/wire/)
    from golden_wire import main as wire_goldens
    wire_goldens([])
    return 0


if __name__ == "__main__":
    sys.exit(main())
