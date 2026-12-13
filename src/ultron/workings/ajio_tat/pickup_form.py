"""AJIO "Seller Pickup Issue" form (Microsoft Forms), sent after the pickup tickets: one response a
day per courier whose parcels are still not picked up past their pickup deadline.

The form: seller name, POB (last six digits), contact, issue = "Pick-up not done", the courier
(a check box list) and the date from when the pickup is not done. The answers go to the form's
own submit call (the one its page makes: POST .../forms('<id>')/responses), each answer
{questionId, answer1}: text as is, a single choice its text, a check box list a JSON list, a date
yyyy-MM-dd. AJIO_PICKUP_FORM=1 sends; otherwise the responses are only listed (dry run).
"""
from __future__ import annotations

import json
import logging
import uuid
from datetime import datetime, timedelta, timezone

from ultron.core import http

from ..core.config import env

log = logging.getLogger("bindal.ajio_tat.form")

# The form's address and its question ids are settings (GitHub secrets / .env), never in this public repo:
# AJIO_PICKUP_FORM_URL = its submit address (POST .../forms('<id>')/responses, from the form page's own call);
# AJIO_PICKUP_FORM_QUESTIONS = the question ids, `name=id` pairs, comma separated, for these names:
QUESTIONS = ("seller", "pob", "contact", "issue", "courier", "since")   # issue: Pick-up not done / Partial Handover;
                                                                        # courier: the list on the "Pick-up not done" path


def form_settings() -> tuple[str, dict[str, str]]:
    """(submit address, question name -> id); raises naming what is missing."""
    url = env("AJIO_PICKUP_FORM_URL")
    pairs = (x.split("=", 1) for x in env("AJIO_PICKUP_FORM_QUESTIONS").split(",") if "=" in x)
    q = {k.strip(): v.strip() for k, v in pairs}
    missing = [n for n in QUESTIONS if not q.get(n)]
    if not url or missing:
        raise RuntimeError("Setting " + " / ".join((["AJIO_PICKUP_FORM_URL"] if not url else [])
                                                   + ([f"AJIO_PICKUP_FORM_QUESTIONS ({', '.join(missing)})"] if missing else []))
                           + " is missing: set it as a GitHub secret or in .env")
    return url, q


COURIERS = {"BLUEDART": "Bluedart", "XPRESSBEES": "Xpressbees", "SHADOWFAX": "Shadowfax",
            "DELHIVERY": "Delhivery", "SHIPROCKET": "Shiprocket", "BLITZ": "Blitz"}


def form_courier(name) -> str | None:
    key = str(name or "").upper().replace(" ", "")
    return next((v for k, v in COURIERS.items() if k in key), None)


def responses(done: list[dict], now) -> list[dict]:
    """Per form courier, the orders the courier's site shows not picked up past their pickup
    deadline (from the pickup ticket run's records): {courier, since, orders}."""
    out: dict[str, dict] = {}
    for d in done:
        if d.get("Courier Site") != "not picked" or d.get("Pickup Deadline") is None:
            continue          # picked up per the courier, or the courier's site not reachable
        if d["Pickup Deadline"] >= now:
            continue          # still within its pickup time
        c = form_courier(d.get("Courier"))
        if not c:
            continue
        r = out.setdefault(c, {"courier": c, "since": d["Pickup Deadline"], "orders": 0})
        r["since"] = min(r["since"], d["Pickup Deadline"])
        r["orders"] += 1
    return sorted(out.values(), key=lambda r: r["courier"])


def submit(courier: str, since) -> None:
    from ..portals.ajio import main_pob
    url, q = form_settings()
    answers = [
        {"questionId": q["seller"], "answer1": env("AJIO_FORM_SELLER", "Bindal Exports Limited")},
        {"questionId": q["pob"], "answer1": main_pob()[-6:]},
        {"questionId": q["contact"], "answer1": env("AJIO_FORM_CONTACT")},
        {"questionId": q["issue"], "answer1": "Pick-up not done"},
        {"questionId": q["courier"], "answer1": json.dumps([courier])},
        {"questionId": q["since"], "answer1": f"{since:%Y-%m-%d}"},
    ]
    now = datetime.now(timezone.utc)
    body = {"startDate": (now - timedelta(minutes=2)).isoformat().replace("+00:00", "Z"),
            "submitDate": now.isoformat().replace("+00:00", "Z"),
            "answers": json.dumps(answers), "submitLanguage": "en-US", "emailReceiptConsent": False}
    r = http.post(url, json=body, timeout=60, headers={
        "Accept": "application/json", "Content-Type": "application/json",
        "Origin": "https://forms.cloud.microsoft", "Referer": "https://forms.cloud.microsoft/",
        "x-ms-form-request-ring": "business", "x-ms-form-request-source": "ms-formweb",
        "x-correlationid": str(uuid.uuid4()), "x-usersessionid": str(uuid.uuid4()),
        "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) "
                      "Chrome/141.0.0.0 Safari/537.36"})
    if r.status_code not in (200, 201):
        raise RuntimeError(f"form not accepted: HTTP {r.status_code} {r.text[:200]}")
    log.info("Pickup form sent: %s since %s", courier, f"{since:%d %b}")


def send_forms(done: list[dict], now, already: set[str], claim=None) -> tuple[list[str], set[str]]:
    """Send today's forms (a courier once a day: `already` = couriers sent today, from the log).
    claim(couriers): writes them into the day's log before any form goes; when it fails nothing is sent
    (a form sent but not logged would go again on the next run). Telegram lines, and the couriers sent now."""
    want = [r for r in responses(done, now) if r["courier"] not in already]
    if not want:
        return [], set()
    live = env("AJIO_PICKUP_FORM", "").lower() in ("1", "true", "yes")
    if live and not env("AJIO_FORM_CONTACT"):
        return ["⚠️ AJIO pickup form not sent: AJIO_FORM_CONTACT (contact number) is not set"], set()
    if live:
        try:
            from ..portals.ajio import main_pob
            form_settings()
            main_pob()
        except Exception as exc:  # noqa: BLE001 - named, nothing sent
            return [f"⚠️ AJIO pickup form not sent: {str(exc)[:160]}"], set()
    if live:
        try:
            if claim is None:
                raise RuntimeError("no log of the forms sent today")
            claim({r["courier"] for r in want})
        except Exception as exc:  # noqa: BLE001 - no log, no form: a second run would send it again
            log.exception("Pickup forms not logged")
            return [f"⚠️ AJIO pickup form not sent: the day's log was not saved ({str(exc)[:120]})"], set()
    lines, sent = [], set()
    for r in want:
        what = f"{r['courier']} ({r['orders']} orders, not picked up since {r['since']:%d %b})"
        if not live:
            lines.append(f"📝 would send the AJIO pickup form: {what}")
            continue
        try:
            submit(r["courier"], r["since"])
            sent.add(r["courier"])
            lines.append(f"📝 AJIO pickup form sent: {what}")
        except Exception as exc:  # noqa: BLE001 - the other couriers still go
            log.exception("Pickup form for %s not sent", r["courier"])
            lines.append(f"⚠️ AJIO pickup form for {r['courier']} not sent: {str(exc)[:120]}")
    return lines, sent
