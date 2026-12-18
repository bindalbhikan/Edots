"""Daily ready stock in OMSGuru (10 AM; owner, 3 Dec 2026): first what the last run put in is taken out, then today's is put in.

  Drive AGENT WORK/STOCK UPDATE/MASTER-SKU.xlsx            SKU, QTY: the stock to put in (the owner's list)
  Drive AGENT WORK/STOCK UPDATE/<YEAR>/<MONTH>/<DD-MM-YYYY>/STOCK REMOVED.xlsx, STOCK ADD.xlsx    what each run did

REMOVE: of every SKU in the last STOCK ADD.xlsx, what is still in the rack; pieces sold or blocked since are not touched, and no
other SKU or rack is. ADD: up to the list's QTY (the rack is empty after the removal), so a second run never doubles it.
A second run the same day moves only what changed in the list since (STOCK CHANGED.xlsx); an unchanged list changes nothing.
The list is checked before anything is removed; a removal that did not work stops the run before the ADD.
"""
from __future__ import annotations

import argparse
import logging
import tempfile
import time
from datetime import date, datetime
from pathlib import Path

from python_calamine import CalamineWorkbook

from ultron.portals.omsguru import OmsGuruClient

from ..core import clients, rust_shadow, telegram
from ..core.app import run_bot
from ..core.config import env, required
from ..core.drive import XLSX, DriveFolder, agent_folder
from ..core.xlsx import write_sheets
from . import oms

log = logging.getLogger("bindal.stock_update")

FOLDER = "STOCK UPDATE"
LIST = "MASTER-SKU.xlsx"
ADDED, REMOVED, CHANGED = "STOCK ADD.xlsx", "STOCK REMOVED.xlsx", "STOCK CHANGED.xlsx"
PLANNED, DONE = "PLANNED", "DONE"


def read_list(path: Path, empty: bool = False) -> dict[str, int]:
    """SKU -> QTY of the first sheet. Raises on a missing column, a QTY that is no whole number or a SKU listed twice: the
    run stops before it changes anything. empty: a list without any piece is fine (a STOCK ADD.xlsx whose stock went out)."""
    with CalamineWorkbook.from_path(str(path)) as wb:
        rows = wb.get_sheet_by_index(0).to_python(skip_empty_area=False)
    try:
        out = list_of(rows, path.name, empty)
    except ValueError as exc:
        rust_shadow.rec().add("lists", {"name": path.name, "rows": rows, "error": str(exc)})
        raise
    if any(out.values()):
        rust_shadow.rec().add("lists", {"name": path.name, "rows": rows, "out": out})
    return out


def list_of(rows: list[list], name: str, empty: bool = False) -> dict[str, int]:
    """read_list on a sheet's rows (`name` for the errors)."""
    head = [str(v).strip().upper() for v in rows[0]] if rows else []
    if "SKU" not in head or "QTY" not in head:
        raise ValueError(f"{name} needs the columns SKU and QTY")
    s, q = head.index("SKU"), head.index("QTY")
    out: dict[str, int] = {}
    bad, twice = [], []
    for row in rows[1:]:
        sku, qty = str(row[s]).strip().upper(), row[q]
        if not sku and qty in ("", None):
            continue
        try:
            number = float(qty)
            whole = int(number)
        except (TypeError, ValueError, OverflowError):
            number, whole = -1.0, -1
        if not sku or whole < 0 or number != whole:
            bad.append(f"{sku or '(no SKU)'} = {qty!r}")
        elif sku in out:
            twice.append(sku)
        else:
            out[sku] = whole
    if bad or twice:
        raise ValueError(f"{name}: " + "; ".join(
            ([f"QTY not a whole number: {', '.join(bad[:8])}"] if bad else [])
            + ([f"listed twice: {', '.join(twice[:8])}"] if twice else [])))
    if not empty and not any(out.values()):
        raise ValueError(f"{name} has no SKU with a QTY")
    return out


def day_names(day: date) -> tuple[str, str, str]:
    return f"{day:%Y}", f"{day:%B}".upper(), f"{day:%d-%m-%Y}"


def stock_days(root: DriveFolder, today: date) -> list[tuple[date, DriveFolder]]:
    """Every day folder before today, newest first."""
    days = []
    for year, y in root.children().items():
        if not (year.isdigit() and len(year) == 4 and y["mimeType"] == DriveFolder.FOLDER):
            continue
        for m in DriveFolder(y["id"], root.http).children().values():
            if m["mimeType"] != DriveFolder.FOLDER:
                continue
            for name, d in DriveFolder(m["id"], root.http).children().items():
                try:
                    day = datetime.strptime(name, "%d-%m-%Y").date()
                except ValueError:
                    continue
                if day < today:
                    days.append((day, DriveFolder(d["id"], root.http)))
    return sorted(days, key=lambda x: x[0], reverse=True)


def last_added(days: list[tuple[date, DriveFolder]]) -> tuple[date, DriveFolder] | None:
    """The newest day (of stock_days) with a STOCK ADD.xlsx: the last stock put in."""
    return next(((day, f) for day, f in days if ADDED in f.children()), None)


def removed_since(days: list[tuple[date, DriveFolder]], last: date, work: Path) -> tuple[date, Path] | None:
    """A later day's STOCK REMOVED.xlsx that took out the stock put in on `last`: a day whose removal ran and whose ADD
    then failed, so it has no STOCK ADD.xlsx and `last` is still the newest one (12 Dec 2026: the next run took the same
    stock out again, which removed returns and hand putaways from the rack). Raises when such a record cannot be read:
    nothing is removed on a guess."""
    for day, folder in days:                # newest first
        if day <= last:
            return None
        if REMOVED not in folder.children():
            continue
        path = folder.download(REMOVED, work / f"removed {day:%d-%m-%Y}" / REMOVED)
        if path is None:
            raise RuntimeError(f"{REMOVED} of {day:%d-%m-%Y} not read: nothing changed")
        if put_in_on(path) == f"{last:%d-%m-%Y}":
            return day, path
    return None


def to_remove(added: dict[str, int], rack: dict[str, int]) -> dict[str, int]:
    """What is left of the last stock: never more than was put in, never more than is there."""
    return {sku: n for sku, qty in added.items() if (n := min(qty, rack.get(sku, 0))) > 0}


def not_gone(plan: dict[str, int], start: dict[str, int], now: dict[str, int]) -> dict[str, int]:
    """What of the plan is still in the rack, which held start before: pieces above the plan are not the bot's and stay."""
    return {sku: n for sku, qty in plan.items() if (n := min(qty, now.get(sku, 0) - (start.get(sku, 0) - qty))) > 0}


def to_add(wanted: dict[str, int], rack: dict[str, int]) -> dict[str, int]:
    return {sku: n for sku, qty in wanted.items() if (n := qty - max(rack.get(sku, 0), 0)) > 0}


def change_plan(was: dict[str, int], wanted: dict[str, int], rack: dict[str, int]) -> tuple[dict[str, int], dict[str, int]]:
    """(to remove, to add) for the SKUs whose QTY in the list is not what went in today: the rack goes to the new QTY.
    Never more out than was put in; a SKU whose QTY is the same is left alone (pieces sold are not topped up)."""
    out = {sku: n for sku, qty in was.items()
           if wanted.get(sku, 0) < qty and (n := min(qty, rack.get(sku, 0) - wanted.get(sku, 0))) > 0}
    return out, to_add({sku: qty for sku, qty in wanted.items() if qty > was.get(sku, 0)}, rack)


def _not_gone(plan: dict[str, int], start: dict[str, int], now: dict[str, int]) -> dict[str, int]:
    left = not_gone(plan, start, now)
    rust_shadow.rec().add("not_gone", {"plan": plan, "start": start, "now": now, "left": left})
    return left


def remove(client: OmsGuruClient, warehouse: str, rack: str, plan: dict[str, int], start: dict[str, int],
           notes: list[str]) -> dict[str, int]:
    """Take the planned pieces out of a rack that held start; SKU -> pieces removed. Raises when nothing could be removed.
    An earlier try's plan goes on where it stopped: what is gone already is not sent again."""
    left = _not_gone(plan, start, oms.rack_stock(client, rack))
    if left:
        before = sum(left.values())
        _, errors = oms.run_import(client, f"stock_remove_{date.today():%Y%m%d}.csv", oms.import_csv(warehouse, rack, "REMOVE", left))
        for wait in (0, 20, 40, 60):
            time.sleep(wait)
            left = _not_gone(plan, start, oms.rack_stock(client, rack))
            if not left:
                break
        if sum(left.values()) >= before:
            raise RuntimeError("OMSGuru did not remove the last stock, so no new stock was added"
                               + (f" ({next(iter(errors.values()))[:120]})" if errors else ""))
    if left:
        notes.append(f"Not removed, still in {rack}: {sum(left.values()):,} pieces of {len(left)} SKUs ({', '.join(list(left)[:6])})")
    return {sku: n - left.get(sku, 0) for sku, n in plan.items() if n > left.get(sku, 0)}


def add(client: OmsGuruClient, warehouse: str, rack: str, wanted: dict[str, int], today: date) -> tuple[dict[str, int], dict[str, str]]:
    """Put the list's stock in: (SKU -> QTY in, SKU -> why it was not). Raises when no stock went live."""
    # Today's putaway for this rack, of an earlier try or made by hand, holds the stock already: it is used, never a second made.
    todays = [(p, oms.putaway_lines(client, p.id)) for p in oms.putaways(client) if p.name.startswith(f"{today:%Y-%m-%d}-")]
    mine = [(p, lines) for p, lines in todays if any(r == rack.upper() for r, _ in lines)]
    done = [lines for p, lines in mine if p.status == "Completed"]
    if done:
        have: dict[str, int] = {}
        for lines in done:
            for (r, sku), n in lines.items():
                if r == rack.upper():
                    have[sku] = have.get(sku, 0) + n
        return have, {sku: "today's stock was in OMSGuru already, without this SKU" for sku in wanted if sku not in have}
    rack_now = oms.rack_stock(client, rack)
    plan = to_add(wanted, rack_now)
    rust_shadow.rec().put("add", {"wanted": wanted, "rack": rack_now, "plan": plan})
    if not plan:
        return dict(wanted), {}
    failed = put_away(client, warehouse, rack, plan, [p for p, _ in mine], today)
    return {sku: qty for sku, qty in wanted.items() if sku not in failed}, failed


def put_away(client: OmsGuruClient, warehouse: str, rack: str, plan: dict[str, int], waiting: list[oms.Putaway],
             today: date) -> dict[str, str]:
    """Import the plan and complete its putaway (waiting: an earlier try's open one, used instead); SKU -> why it did not go in."""
    errors: dict[str, str] = {}
    if not waiting:
        known = {p.id for p in oms.putaways(client)}
        text, errors = oms.run_import(client, f"stock_add_{today:%Y%m%d}.csv", oms.import_csv(warehouse, rack, "ADD", plan))
        for _ in range(12):
            waiting = [p for p in oms.putaways(client) if p.id not in known and p.status != "Completed"]
            if waiting:
                break
            time.sleep(10)
        if not waiting:
            raise RuntimeError(f"No putaway came from the ADD import: {text[:150]}")
    if len(waiting) != 1:
        raise RuntimeError(f"{len(waiting)} open putaways for {rack} today, complete or cancel them by hand: "
                           + ", ".join(p.id for p in waiting))
    lines = oms.putaway_lines(client, waiting[0].id)
    wrong = [f"{r} {sku} {n}" for (r, sku), n in lines.items() if r != rack.upper() or n > plan.get(sku, 0)]
    if wrong or not lines:
        raise RuntimeError(f"Putaway {waiting[0].id} is not today's stock ({', '.join(wrong[:4]) or 'empty'}): not completed")
    oms.complete_putaway(client, waiting[0].id)
    return {sku: errors.get(sku) or "not on the putaway" for sku in plan if (rack.upper(), sku) not in lines}


def run(args) -> int:
    rec = rust_shadow.start("stock-update")
    try:
        return _run(args, rec)
    except Exception as exc:
        rec.put("error", str(exc))
        raise
    finally:
        rec.save()


def _run(args, rec) -> int:
    warehouse, rack = required("STOCK_UPDATE_WAREHOUSE"), env("STOCK_UPDATE_RACK", "READY-STOCK")
    today = date.today()
    work = Path(tempfile.mkdtemp(prefix="stock_update_"))
    root = agent_folder(FOLDER)
    source = root.download(LIST, work / LIST) if root else None
    if root is None or source is None:
        raise RuntimeError(f"AGENT WORK/{FOLDER}/{LIST} not found: nothing changed")
    wanted = read_list(source)
    rec.put("today", today)
    rec.put("wanted", wanted)
    names = day_names(today)
    done = agent_folder(FOLDER, *names)
    have = done.children() if done else {}
    if ADDED in have:
        return change_today(args, rec, done, CHANGED in have, wanted, warehouse, rack, today, work)
    days = stock_days(root, today)
    last = last_added(days)
    added = read_list(p, empty=True) if last and (p := last[1].download(ADDED, work / "last" / ADDED)) else {}
    earlier = removed_since(days, last[0], work) if last else None      # a later day took this stock out already
    if earlier and read_removed(earlier[1])[3]:
        log.info("The stock of %s was taken out on %s already", last[0], earlier[0])
        added = {}
    rec.put("last", last[0] if last else None)
    rec.put("added", added)

    client = clients.omsguru()
    client.set_warehouse(warehouse)
    if args.dry_run:
        now = oms.rack_stock(client, rack)
        out = to_remove(added, now)
        rest = {sku: n - out.get(sku, 0) for sku, n in now.items()}
        plan = to_add(wanted, rest)
        rec.put("dry", {"rack": now, "remove": out, "rest": rest, "add": plan})
        print(f"DRY RUN {rack}: last stock of {last[0] if last else '-'}: {sum(added.values()):,} put in, {sum(out.values()):,} to remove "
              f"({len(out)} SKUs); to add {sum(plan.values()):,} ({len(plan)} SKUs). Nothing changed.")
        return 0

    notes: list[str] = []
    day = agent_folder(FOLDER, *names, create=True)
    if day is None:
        raise RuntimeError(f"Drive folder {'/'.join(names)} could not be made: nothing changed")
    record = day.download(REMOVED, work / REMOVED) if REMOVED in have else None
    if record:          # an earlier try today got this far
        added, start, removed, finished = read_removed(record)
    elif earlier and not read_removed(earlier[1])[3]:
        # a later day's removal of this stock broke off: it goes on with that plan, never a new one
        added, start, _, finished = read_removed(earlier[1])
        removed = {}
        notes.append(f"The removal of {earlier[0]:%d %b} broke off: it goes on with that day's plan")
    else:
        start, removed, finished = oms.rack_stock(client, rack), {}, not added
        if earlier:
            notes.append(f"The stock of {last[0]:%d %b} was taken out on {earlier[0]:%d %b} already (no stock was "
                         "added that day): nothing removed today")
    on = f"{last[0]:%d-%m-%Y}" if last else ""
    rec.put("start", start)
    rec.put("remove_plan", to_remove(added, start))
    if not finished:
        # the plan is on Drive before anything is sent, so a run that breaks off here goes on with the same plan
        day.put(write_removed(work / REMOVED, added, start, {}, on, PLANNED), XLSX)
        removed = remove(client, warehouse, rack, to_remove(added, start), start, notes)
    if not (record and finished):
        day.put(write_removed(work / REMOVED, added, start, removed, on, DONE), XLSX)
    put_in, failed = add(client, warehouse, rack, {k: v for k, v in wanted.items() if v}, today)
    now = oms.rack_stock(client, rack)
    day.put(write_added(work / ADDED, put_in, wanted, failed), XLSX)
    missing = [sku for sku in put_in if now.get(sku, 0) <= 0]
    if missing:
        notes.append(f"0 in {rack} after the update (sold at once, or not live yet): {', '.join(missing[:8])}")
    if failed:
        notes.append(f"Not added: {len(failed)} SKUs, " + "; ".join(f"{k}: {v[:60]}" for k, v in list(failed.items())[:5]))
    text = message(today, last[0] if last else None, added, removed, put_in, notes)
    rec.put("result", {"added": added, "removed": removed, "put_in": put_in, "failed": failed, "notes": notes,
                       "rack_after": now, "missing": missing, "text": text})
    print(text) if args.no_telegram else telegram.send(text)
    return 0


def change_today(args, rec, day: DriveFolder, has_record: bool, wanted: dict[str, int], warehouse: str, rack: str,
                 today: date, work: Path) -> int:
    """Today's stock is in already: only what changed in the list since goes out or in (18 Dec 2026: SKUs set to 0 after the
    10 AM run stayed at 100 on the portals, the second run only said "already done")."""
    path = day.download(ADDED, work / "today" / ADDED)
    if path is None:
        raise RuntimeError(f"Today's {ADDED} not read: nothing changed")
    was = read_list(path, empty=True)
    broken = None
    if has_record:
        record = day.download(CHANGED, work / "today" / CHANGED)
        if record is None:
            raise RuntimeError(f"Today's {CHANGED} not read: nothing changed")
        broken = read_changed(record)
    goal = {sku: n for sku, n in wanted.items() if n}
    if not broken and goal == {sku: n for sku, n in was.items() if n}:
        log.info("Today's stock is in already and the list is the same")
        text = f"📦 <b>Stock update · {today:%d %b %Y}</b>\n\nAlready done today, nothing changed."
        rec.put("already", text)
        print(text) if args.no_telegram else telegram.send(text)
        return 0

    client = clients.omsguru()
    client.set_warehouse(warehouse)
    if args.dry_run:
        out, plus = change_plan(was, goal, oms.rack_stock(client, rack))
        print(f"DRY RUN {rack}: today's stock is in; the list changed since: {sum(out.values()):,} to remove ({len(out)} SKUs), "
              f"{sum(plus.values()):,} to add ({len(plus)} SKUs). Nothing changed.")
        return 0

    notes: list[str] = []
    removed: dict[str, int] = {}

    def take_out(old: dict[str, int], new: dict[str, int], start: dict[str, int], plan: dict[str, int]) -> dict[str, int]:
        """Remove the plan, then put what today's stock now is on Drive: the next run removes by it."""
        gone = remove(client, warehouse, rack, plan, start, notes) if plan else {}
        for sku, n in gone.items():
            removed[sku] = removed.get(sku, 0) + n
        now_in = {sku: n for sku, qty in old.items()
                  if (n := min(qty, new.get(sku, 0) + plan.get(sku, 0) - gone.get(sku, 0))) > 0}
        day.put(write_added(work / ADDED, now_in, {}, {}), XLSX)
        day.put(write_changed(work / CHANGED, old, new, start, plan, DONE), XLSX)
        return now_in

    if broken:      # an earlier try's removal goes on with its own plan, never a new one
        was = take_out(*broken)
    start = oms.rack_stock(client, rack)
    out, _ = change_plan(was, goal, start)
    # the plan is on Drive before anything is sent
    day.put(write_changed(work / CHANGED, was, goal, start, out, PLANNED), XLSX)
    was = take_out(was, goal, start, out)
    _, plus = change_plan(was, goal, oms.rack_stock(client, rack))
    failed: dict[str, str] = {}
    if plus:
        waiting = [p for p in oms.putaways(client) if p.name.startswith(f"{today:%Y-%m-%d}-") and p.status != "Completed"
                   and any(r == rack.upper() for r, _ in oms.putaway_lines(client, p.id))]
        failed = put_away(client, warehouse, rack, plus, waiting, today)
    put_in = {**was, **{sku: n for sku, n in goal.items() if n > was.get(sku, 0) and sku not in failed}}
    day.put(write_added(work / ADDED, put_in, goal, failed), XLSX)
    added = {sku: n for sku, n in plus.items() if sku not in failed}
    if failed:
        notes.append(f"Not added: {len(failed)} SKUs, " + "; ".join(f"{k}: {v[:60]}" for k, v in list(failed.items())[:5]))
    text = change_message(today, removed, added, notes)
    rec.put("change", {"was": was, "goal": goal, "removed": removed, "added": added, "failed": failed, "text": text})
    print(text) if args.no_telegram else telegram.send(text)
    return 0


def write_added(path: Path, put_in: dict, wanted: dict, failed: dict) -> Path:
    return write_sheets(path, [("STOCK ADD", ["SKU", "QTY"], list(put_in.items())),
                               *([("NOT ADDED", ["SKU", "QTY", "REASON"], [[k, wanted[k], v] for k, v in failed.items()])]
                                 if failed else [])])


def write_changed(path: Path, was: dict, goal: dict, start: dict, out: dict, status: str) -> Path:
    """One row per SKU of today's stock or the list; TO REMOVE is the plan a broken off run goes on with."""
    return write_sheets(path, [("STOCK CHANGED", ["SKU", "PUT IN", "NEW QTY", "IN RACK", "TO REMOVE", "STATUS"], [
        [sku, was.get(sku, 0), goal.get(sku, 0), start.get(sku, 0), out.get(sku, 0), status] for sku in {**was, **goal}])])


def read_changed(path: Path) -> tuple[dict[str, int], dict[str, int], dict[str, int], dict[str, int]] | None:
    """(put in, new QTY, in the rack before, to remove) of a change whose removal broke off; None when it was finished."""
    with CalamineWorkbook.from_path(str(path)) as wb:
        rows = [r for r in wb.get_sheet_by_index(0).to_python(skip_empty_area=False)[1:] if r and r[0]]
    if all(r[5] == DONE for r in rows):
        return None
    was, goal, start, out = ({str(r[0]): int(r[i]) for r in rows} for i in (1, 2, 3, 4))
    return was, goal, start, {sku: n for sku, n in out.items() if n}


def change_message(today: date, removed: dict, added: dict, notes: list[str]) -> str:
    lines = [f"📦 <b>Stock update · {today:%d %b %Y}</b>", "", "MASTER-SKU.xlsx changed since today's run, the rack now follows it:",
             f"➖ Removed: <b>{sum(removed.values()):,}</b> pieces, {len(removed)} SKUs",
             f"➕ Added: <b>{sum(added.values()):,}</b> pieces, {len(added)} SKUs"]
    if notes:
        lines += ["", "⚠️ <b>Notes</b>", *(f"• {telegram.esc(n)}" for n in notes)]
    return "\n".join([*lines, "", f"📁 Drive: AGENT WORK / {FOLDER} / {' / '.join(day_names(today))}"])


def write_removed(path: Path, added: dict, start: dict, removed: dict, on: str, status: str) -> Path:
    plan = to_remove(added, start)
    return write_sheets(path, [("STOCK REMOVED", ["SKU", "PUT IN", "PUT IN ON", "IN RACK", "SOLD / BLOCKED", "REMOVED", "STATUS"], [
        [sku, qty, on, start.get(sku, 0), qty - plan.get(sku, 0), removed.get(sku, 0), status] for sku, qty in added.items()])])


def put_in_on(path: Path) -> str:
    """The day (dd-mm-yyyy) whose stock a STOCK REMOVED.xlsx took out; "" when it names none."""
    with CalamineWorkbook.from_path(str(path)) as wb:
        rows = [r for r in wb.get_sheet_by_index(0).to_python(skip_empty_area=False)[1:] if r and r[0]]
    return str(rows[0][2]).strip() if rows else ""


def read_removed(path: Path) -> tuple[dict[str, int], dict[str, int], dict[str, int], bool]:
    """(put in, in the rack before, removed, finished)"""
    with CalamineWorkbook.from_path(str(path)) as wb:
        rows = [r for r in wb.get_sheet_by_index(0).to_python(skip_empty_area=False)[1:] if r and r[0]]
    return ({str(r[0]): int(r[1]) for r in rows}, {str(r[0]): int(r[3]) for r in rows},
            {str(r[0]): int(r[5]) for r in rows if r[5]}, all(r[6] == DONE for r in rows))


def message(today: date, last: date | None, added: dict, removed: dict, put_in: dict, notes: list[str]) -> str:
    used = sum(added.values()) - sum(removed.values())
    lines = [f"📦 <b>Stock update · {today:%d %b %Y}</b>", "",
             f"➖ Removed (stock of {last:%d %b}): <b>{sum(removed.values()):,}</b> pieces, {len(removed)} SKUs"
             if last else "➖ Removed: nothing, no earlier stock",
             *([f"🛒 Sold or blocked since: {used:,} pieces"] if last else []),
             f"➕ Added: <b>{sum(put_in.values()):,}</b> pieces, {len(put_in)} SKUs"]
    if notes:
        lines += ["", "⚠️ <b>Notes</b>", *(f"• {telegram.esc(n)}" for n in notes)]
    return "\n".join([*lines, "", f"📁 Drive: AGENT WORK / {FOLDER} / {' / '.join(day_names(today))}"])


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py stock-update", description="Ready stock: yesterday's out, today's in (OMSGuru)")
    p.add_argument("--dry-run", action="store_true", help="show what would be removed and added, change nothing")
    p.add_argument("--no-telegram", action="store_true", help="print the report instead of sending it")
    return run_bot("Stock update", p, run, argv, key="stock-update")
