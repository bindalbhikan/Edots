"""Every 3 hours: OMSGuru Push Inventory on every channel with inventory sync on.

The same as Channel > List Channels > (channel) > Related Actions > Push Inventory, one channel
after the other. After the run Telegram gets one message, channel by channel: pushed or failed.
"""
from __future__ import annotations

import argparse
import logging

from ..core import telegram
from ..core.app import run_bot
from ..core.config import csv_list
from ..core import clients, rust_shadow

log = logging.getLogger("bindal.inv_push")


def run(args) -> int:
    rec = rust_shadow.start("inv-retry" if args.retry_failed else "inv-push")
    try:
        return _run(args, rec)
    finally:
        rec.save()


def _run(args, rec: rust_shadow.Recorder) -> int:
    """The run; `rec` keeps what the Rust shadow redoes: the channels picked and the summary (never the push); with
    --retry-failed (bot inv-retry) the Failed tab walk (failed.py records each page and retry)."""
    client = clients.omsguru()
    if args.retry_failed:
        from .failed import retry_failed
        rec.put("dry", bool(args.dry_run))
        try:
            count = retry_failed(client, args.dry_run)
        except Exception as exc:
            rec.put("error", f"{type(exc).__name__}: {exc}")
            raise
        rec.put("processed", count)
        log.info("Failed listings %s: %d", "found" if args.dry_run else "accepted for retry", count)
        return 0
    skip = set(csv_list("INV_PUSH_SKIP"))           # channel ids never pushed
    every = client.channels()
    channels = [c for c in every if c["inventory_sync"] and c["id"] not in skip]
    rec.put("channels", [{k: c.get(k) for k in ("id", "channel", "name", "inventory_sync")} for c in every])
    rec.put("skip", sorted(skip))
    rec.put("dry", bool(args.dry_run))
    rec.put("picked", [c["id"] for c in channels])
    if not channels:
        raise RuntimeError("No OMSGuru channel with inventory sync on found (Channel > List Channels)")
    log.info("Pushing inventory on %d channels: %s", len(channels),
             ", ".join(f"{c['channel']} ({c['id']})" for c in channels))
    if args.dry_run:
        log.info("dry run: nothing pushed")
        return 0
    lines, failed = [], 0
    for c in channels:
        label = f"{c['channel']} ({c['name'] or c['id']})"
        try:
            log.info("%s: %s", label, client.push_inventory(c["id"]) or "pushed")
            lines.append(f"✅ {telegram.esc(label)}")
            rec.add("pushed", {"id": c["id"], "error": None})
        except Exception as exc:  # noqa: BLE001 - the other channels are still pushed
            log.exception("%s: push failed", label)
            rec.add("pushed", {"id": c["id"], "error": str(exc)})
            failed += 1
            lines.append(f"❌ {telegram.esc(label)}: {telegram.esc(str(exc)[:150])}")
    head = (f"⚠️ <b>OMSGuru inventory push</b>: {failed} of {len(channels)} channels failed" if failed
            else f"📦 <b>OMSGuru inventory push</b>: all {len(channels)} channels pushed")
    msg = f"{head}\n\n" + "\n".join(lines)
    rec.put("text", msg)
    print(msg) if args.no_telegram else telegram.send(msg)
    return 1 if failed else 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py inv-push", description="OMSGuru Push Inventory on every channel")
    p.add_argument("--retry-failed", action="store_true", help="retry only failed listings in each warehouse")
    p.add_argument("--dry-run", action="store_true", help="list the channels only, push nothing")
    p.add_argument("--no-telegram", action="store_true", help="print the summary instead of sending it")
    return run_bot("OMSGuru inventory push", p, run, argv)
