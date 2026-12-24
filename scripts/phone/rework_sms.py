"""Work again the courier SMS already on the SMS sheet (Phone OTP Sheet 2026), oldest first:
each POD behind an SMS link downloaded and read here, sent with the SMS to the sheet's Apps Script
(rework=1), which files it like a new one - the PDF into Drive AGENT WORK/RETURN PODS/<date>/, its
AWBs into RETURN PODS MASTER, the SMS row's Agent note and OTP SHEET checkbox. Links that expired
(Shadowfax answers 410 after a while) are noted on the row. Nothing is filed twice.

    python scripts/phone/rework_sms.py [--since 2026-09-01]     every courier SMS (from that day)
    python scripts/phone/rework_sms.py --pending [--days 2]     catch-up (.github/workflows/sms-catchup.yml):
                                                                only SMS the script did not work (no Agent
                                                                note), that failed (error) or whose POD
                                                                did not come for a reason other than an
                                                                expired link; Telegram hears of any still failing

SMS_WEBAPP_URL / SMS_WEBAPP_KEY: the web app's /exec URL and its key (the app's "SMS to sheet" settings).
With RUST_SHADOW=1 the run records what its rules read and answered (output/shadow/sms-catchup/bundle.json) for the
Rust shadow (rust/docs/shadows.md); the POD downloads and the web app's answers are recorded, never redone.
"""
from __future__ import annotations

import argparse
import base64
import logging
import re
import sys
from datetime import timedelta
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "src"))

from edots.core import http  # noqa: E402
from edots.workings.core import rust_shadow  # noqa: E402
from edots.workings.core.config import env, load_dotenv, required  # noqa: E402

log = logging.getLogger("edots.sms_catchup")

COURIERS = re.compile(r"DLHVRY|SFX|XPBEES|EKART", re.I)
LINK = re.compile(r"https?://\S+")
EXPIRED = re.compile(r"HTTP 4\d\d|not a PDF")
# a courier SMS with something to file: a code or a POD link ("picked up today by rider" has neither,
# so the script leaves no note on it and the catch-up must not take it for a missed one)
WORK = re.compile(r"https?://|\bOTP\b|\bcode\b", re.I)


def pod(body: str, seen: dict | None = None) -> dict:
    """The fields the phone sends for an SMS's POD (the same as the eDots app's sms/Pod.kt). `seen` (the Rust
    shadow) gets the link asked, the answer's status and first 512 bytes (base64), or the error."""
    seen = {} if seen is None else seen
    link = LINK.search(body)
    if not link:
        return {}
    try:
        seen["link"] = link.group(0).rstrip(".,)")
        r = http.get(seen["link"], timeout=60, headers={"User-Agent": "Mozilla/5.0 UltronPhone"})
        seen["status"], seen["head"] = r.status_code, base64.b64encode(r.content[:512]).decode()
        if r.status_code != 200:
            return {"pdferror": f"HTTP {r.status_code}"}
        if not r.content.startswith(b"%PDF-"):
            head = r.content[:512].lstrip().lower()
            if head.startswith(b"<") and b"html" in head:     # Shadowfax's HTML sheets: saved as a PDF by the script
                return {"html": base64.b64encode(r.content).decode()}
            return {"pdferror": "link is not a PDF"}
        # PDFium (C++, already installed for the labels): parsePod gives the same AWBs on 13 real PODs as with pypdf
        import pypdfium2 as pdfium
        doc, pieces = pdfium.PdfDocument(r.content), []
        try:
            for i in range(len(doc)):
                page = doc[i]
                tp = page.get_textpage()
                pieces.append(tp.get_text_range())
                tp.close()
                page.close()
        finally:
            doc.close()
        text = "\n".join(pieces)
        return {"pdf": base64.b64encode(r.content).decode(), "pdftext": text}
    except Exception as exc:  # noqa: BLE001 - noted on the row, the rest go on
        seen["error"] = str(exc)
        return {"pdferror": str(exc)[:80]}


def pending(note: str) -> bool:
    """A row the catch-up works again: never worked, failed, or its POD missed for a passing reason."""
    note = note.strip()
    if not note or note.startswith("error"):
        return True
    m = re.search(r"POD not downloaded(?: \(([^)]*)\))?", note)
    return bool(m) and not EXPIRED.search(m.group(1) or "")


def sms_rows():
    import gspread
    from edots.core.retry import backoff, retry_call
    from edots.workings.core.gauth import credentials

    def read():
        return gspread.authorize(credentials(["https://www.googleapis.com/auth/spreadsheets"])).open_by_key(
            required("SMS_SHEET_ID")).worksheet("SMS").get_all_values()[1:]

    # Google Sheets answers a 503 now and then (24 Dec 2026 failed the 9 AM run): only reading, so asked again
    return retry_call(read, tries=lambda exc: 5 if exc.code == 429 or exc.code >= 500 else 1, wait=backoff(10, 60),
                      on=(gspread.exceptions.APIError,), log=log, what="SMS sheet")


def main() -> int:
    load_dotenv()
    rec = rust_shadow.start("sms-catchup")
    try:
        code = _main(rec)
        rec.put("exit", code)
        return code
    except Exception as exc:
        rec.put("crash", f"{type(exc).__name__}: {exc}")
        print(f"ERROR {type(exc).__name__}: {exc}")      # the line the run watcher reads
        raise
    finally:
        rec.save()


def _main(rec: rust_shadow.Recorder) -> int:
    """The run; `rec` keeps what the Rust shadow redoes (rows picked, fields sent, lines printed, the Telegram text)
    and the answers it replays (the sheet, each POD download, the web app's answer)."""
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--since", default="", help="only SMS of this day (YYYY-MM-DD) or later")
    p.add_argument("--pending", action="store_true", help="only SMS not worked, failed or without their POD")
    p.add_argument("--days", type=int, default=2, help="--pending: SMS of the last N days (default 2)")
    p.add_argument("--no-telegram", action="store_true", help="--pending: print instead of telling Telegram")
    args = p.parse_args()
    rec.put("args", {"since": args.since, "pending": args.pending, "days": args.days, "no_telegram": args.no_telegram})
    url, key = env("SMS_WEBAPP_URL"), env("SMS_WEBAPP_KEY")
    rec.put("webapp", bool(url and key))
    if not url or not key:
        print("SMS_WEBAPP_URL / SMS_WEBAPP_KEY not set")
        rec.add("log", "SMS_WEBAPP_URL / SMS_WEBAPP_KEY not set")
        return 1

    since = args.since or (f"{rec.now('now') - timedelta(days=args.days):%Y-%m-%d}" if args.pending else "")
    rows = sms_rows()
    rec.put("rows", rows)
    rec.put("since", since)
    todo = sorted((r for r in rows if len(r) > 4 and COURIERS.search(r[1]) and r[3] >= since
                   and (not args.pending or (WORK.search(r[2]) and pending(r[5] if len(r) > 5 else "")))),
                  key=lambda r: r[3])
    rec.put("todo", todo)
    print(f"{len(todo)} courier SMS")
    rec.add("log", f"{len(todo)} courier SMS")
    failed = []
    for r in todo:
        sender, body, time, sim = r[1], r[2], r[3], r[4]
        seen: dict = {}
        fields = {"key": key, "from": sender, "body": body, "time": time, "sim": sim, "rework": "1", **pod(body, seen)}
        sent = {"fetch": seen, "fields": {k: v for k, v in fields.items() if k not in ("key", "pdf", "html", "pdftext")},
                "keys": sorted(k for k in fields if k != "key")}
        try:
            sent["answer"] = http.post(url, data=fields, timeout=180).text
            answer = sent["answer"].strip()[:60]
        except http.FAILED as exc:
            sent["failed"] = type(exc).__name__
            answer = f"error: {type(exc).__name__}"
        finally:
            rec.add("sent", sent)
        if answer != "ok":
            failed.append(f"{time} {sender}: {answer}")
        got = "POD" if fields.get("pdf") else "POD (html)" if fields.get("html") else fields.get("pdferror", "-")
        print(f"{time}  {sender:12}  {got:18}  {answer}")
        rec.add("log", f"{time}  {sender:12}  {got:18}  {answer}")

    if args.pending and todo:
        keys = {(r[1], r[2], r[3]) for r in todo}
        after = sms_rows()
        rec.put("rows_after", after)
        failed += [f"{r[3]} {r[1]}: {r[5][:100]}" for r in after
                   if (r[1], r[2], r[3]) in keys and len(r) > 5 and r[5].startswith("error")]
        if failed:
            from edots.workings.core import telegram
            text = ("⚠️ <b>Returns SMS catch-up</b>\n<i>still failing after a retry</i>\n\n"
                    + "\n".join(telegram.esc(f) for f in failed[:20]))
            rec.put("text", text)
            print(text) if args.no_telegram else telegram.send(text)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
