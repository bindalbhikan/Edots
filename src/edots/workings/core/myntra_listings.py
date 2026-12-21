"""An account's Seller_Listings_Report from the Myntra partner portal, for every working that needs it (colour
grouping, MasterSheet). The 9 AM reports batch makes it there; the workings only read it, none asks for it (owner,
14 Dec 2026). A run by hand may ask (ask=True)."""
from __future__ import annotations

import logging
from datetime import date

from . import clients
from .config import num

log = logging.getLogger("bindal.myntra_listings")

LISTINGS_REPORT_ID = 14   # Seller_Listings_Report (a snapshot, no dates)


def newest_listings_job(jobs: list[dict], since: date) -> dict | None:
    """The newest completed Seller_Listings_Report job created on or after `since`."""
    from ..portals import myntra as mp
    done = [j for j in jobs if j.get("reportId") == LISTINGS_REPORT_ID and str(j.get("status")).upper() == "COMPLETED"
            and j.get("successFile") and (mp._ts(j.get("createdOn")) or date.min) >= since]
    return max(done, key=lambda j: j.get("createdOn") or 0, default=None)


def listings_report(account: str, since: date, ask: bool = False) -> tuple[date, bytes]:
    """(day it was made, CSV bytes) of the account's newest listings report made since that day. None there, or one
    without rows (wrong data; owner, 16 Nov 2026): a new one is asked for and waited for; ask=False raises instead."""
    from ..portals import myntra as mp
    portal = clients.myntra(account)
    job = newest_listings_job(portal.jobs(100), since)
    made, data = date.today(), None
    if job:
        _, data = portal.download(job)
        made = mp._ts(job.get("createdOn")) or made
        if len([ln for ln in data.splitlines() if ln.strip()]) < 2:
            log.warning("%s listings job %s has no rows", account, job.get("id"))
            data = None
    if data is None:
        if not ask:
            raise RuntimeError(f"no {account} listings report with rows since {since} on the portal")
        log.info("%s: no listings report since %s on the portal, asking for one", account, since)
        _, data = portal.collect(portal.schedule(None, None, LISTINGS_REPORT_ID), int(num("MYNTRA_REPORT_WAIT_MINUTES", 40)))
        made = date.today()
    clients.myntra_done(portal, account)
    return made, data
