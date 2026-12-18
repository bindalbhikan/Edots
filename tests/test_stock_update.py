"""Ready stock: the last run's stock out, today's in (owner, 3 Dec 2026)."""
from datetime import date
from types import SimpleNamespace

import pytest

from ultron.workings.core.xlsx import write_sheets
from ultron.workings.stock_update import oms, pipeline as P

TODAY = date(2026, 12, 4)


def test_the_list_is_checked_before_anything_changes(tmp_path):
    def sheet(rows):
        return write_sheets(tmp_path / "MASTER-SKU.xlsx", [("Sheet1", ["SKU", "QTY"], rows)])
    assert P.read_list(sheet([["a-1-s", 100.0], ["A-1-M ", 0]])) == {"A-1-S": 100, "A-1-M": 0}
    for rows, why in (([["A", 1.5]], "whole"), ([["A", "x"]], "whole"), ([["A", -1]], "whole"), ([["A", 1], ["a", 2]], "twice"), ([["A", 0]], "no SKU")):
        with pytest.raises(ValueError, match=why):
            P.read_list(sheet(rows))


def test_only_what_is_left_goes_out_and_a_second_run_never_doubles():
    rack = {"A": 95, "B": 0, "C": 130, "OTHER": 7}
    assert P.to_remove({"A": 100, "B": 100, "C": 100, "GONE": 100}, rack) == {"A": 95, "C": 100}
    assert P.to_add({"A": 100, "B": 100, "C": 100}, rack) == {"A": 5, "B": 100}


class Oms:
    """A rack that does what the imports say."""
    def __init__(self, rack, works=True):
        self.rack, self.works, self.open, self.sent = dict(rack), works, [], []

    def install(self, monkeypatch):
        monkeypatch.setattr(P.time, "sleep", lambda s: None)
        monkeypatch.setattr(oms, "rack_stock", lambda client, rack: dict(self.rack))
        monkeypatch.setattr(oms, "run_import", self.imported)
        monkeypatch.setattr(oms, "putaways", lambda client: [oms.Putaway(str(i), f"{TODAY:%Y-%m-%d}-{i}", s) for i, (s, _) in enumerate(self.open)])
        monkeypatch.setattr(oms, "putaway_lines", lambda client, i: self.open[int(i)][1])
        monkeypatch.setattr(oms, "complete_putaway", self.complete)
        return self

    def imported(self, client, name, data):
        rows = [r.split(",") for r in data.decode().split("\r\n")[1:] if r]
        self.sent.append([(r[2], r[1], int(r[4])) for r in rows])
        if not self.works:
            return "failed", {"A": "refused"}
        if rows[0][2] == "REMOVE":
            for r in rows:
                self.rack[r[1]] -= int(r[4])
        else:
            self.open.append(["Pending", {("READY-STOCK", r[1]): int(r[4]) for r in rows if r[1] != "NEW"}])
        return "ok", {"NEW": "NEW is not defined in our system"} if any(r[1] == "NEW" for r in rows) else {}

    def complete(self, client, i):
        self.open[int(i)][0] = "Completed"
        for (_, sku), n in self.open[int(i)][1].items():
            self.rack[sku] = self.rack.get(sku, 0) + n


def test_out_then_in(monkeypatch):
    o = Oms({"A": 95, "B": 100}).install(monkeypatch)
    notes = []
    assert P.remove(None, "1", "READY-STOCK", {"A": 95, "B": 100}, dict(o.rack), notes) == {"A": 95, "B": 100} and not notes and o.rack == {"A": 0, "B": 0}
    assert P.add(None, "1", "READY-STOCK", {"A": 100, "C": 50, "NEW": 5}, TODAY) == (
        {"A": 100, "C": 50}, {"NEW": "NEW is not defined in our system"})
    assert o.rack == {"A": 100, "B": 0, "C": 50}
    assert P.add(None, "1", "READY-STOCK", {"A": 100, "C": 50}, TODAY) == ({"A": 100, "C": 50}, {}) and len(o.sent) == 2       # again: nothing sent
    o.rack["A"] = 90        # sold since: today's stock is in already, it is not topped up
    assert P.add(None, "1", "READY-STOCK", {"A": 100, "C": 50}, TODAY)[0] == {"A": 100, "C": 50} and len(o.sent) == 2


def test_a_removal_broken_off_goes_on_and_leaves_stock_that_is_not_the_bots(monkeypatch, tmp_path):
    start, added = {"A": 130, "B": 100}, {"A": 100, "B": 100}
    plan = P.to_remove(added, start)
    o = Oms({"A": 30, "B": 100}).install(monkeypatch)          # A was removed, then the run broke off
    assert P.remove(None, "1", "READY-STOCK", plan, start, []) == plan
    assert o.rack == {"A": 30, "B": 0} and o.sent == [[("REMOVE", "B", 100)]]
    path = P.write_removed(tmp_path / "r.xlsx", added, start, {}, "03-12-2026", P.PLANNED)
    assert P.read_removed(path) == (added, start, {}, False)
    path = P.write_removed(tmp_path / "r.xlsx", added, start, plan, "03-12-2026", P.DONE)
    assert P.read_removed(path) == (added, start, plan, True)


def test_a_removal_that_fails_stops_the_run(monkeypatch):
    Oms({"A": 95}, works=False).install(monkeypatch)
    with pytest.raises(RuntimeError, match="no new stock was added"):
        P.remove(None, "1", "READY-STOCK", {"A": 95}, {"A": 95}, [])


def test_an_open_putaway_of_today_is_completed_not_made_again(monkeypatch):
    o = Oms({}).install(monkeypatch)
    o.open = [["Pending", {("READY-STOCK", "A"): 100}]]
    assert P.add(None, "1", "READY-STOCK", {"A": 100}, TODAY) == ({"A": 100}, {}) and o.sent == [] and o.rack == {"A": 100}
    o = Oms({}).install(monkeypatch)
    o.open = [["Pending", {("READY-STOCK", "A"): 500}]]
    with pytest.raises(RuntimeError, match="not completed"):
        P.add(None, "1", "READY-STOCK", {"A": 100}, TODAY)
    assert o.rack == {}


def test_every_rack_row_is_read_or_nothing():
    def page(rows, total):
        body = "".join(f"<tr><td>1</td><td>{r}</td><td>{s}</td><td>{n}</td><td>0</td><td>0</td><td></td></tr>" for r, s, n in rows)
        return ("<body><table><thead><tr>" + "".join(f"<th>{h}</th>" for h in ("", "RackSpace", "Sku Code", "In Stock", "Blocked", "Bad Stock", "Actions"))
                + f"</tr></thead><tbody>{body}</tbody></table><p>Page 1 of 2, showing 2 records out of {total} total</p></body>")
    pages = {1: page([("READY-STOCK", "a", "1,000"), ("OTHER", "A", "5")], 3), 2: page([("READY-STOCK", "B", "0")], 3)}
    client = SimpleNamespace(get=lambda url: SimpleNamespace(text=pages.get(int(url.rsplit(":", 1)[1]), page([], 3))))
    assert oms.rack_stock(client, "READY-STOCK") == {"A": 1000, "B": 0}
    del pages[2]
    with pytest.raises(oms.OmsGuruError, match="2 of 3"):
        oms.rack_stock(client, "READY-STOCK")


def test_the_last_stock_is_the_newest_day_before_today():
    assert P.day_names(TODAY) == ("2026", "DECEMBER", "04-12-2026")
    days = [(date(2026, 12, 3), _Day({})), (date(2026, 12, 2), _Day({P.ADDED: "x"})), (date(2026, 12, 1), _Day({P.ADDED: "y"}))]
    assert P.last_added(days)[0] == date(2026, 12, 2)


class _Day:
    """A day folder on Drive with its files (name -> path)."""
    def __init__(self, files):
        self.files = files

    def children(self):
        return dict.fromkeys(self.files, {})

    def download(self, name, dest):
        return self.files.get(name)


def test_a_stock_taken_out_by_a_later_day_is_not_taken_out_again(tmp_path):
    """12 Dec 2026: day 2 took day 1's stock out, then its ADD failed (no STOCK ADD.xlsx); day 3 took day 1's stock
    out again, which removed returns and hand putaways from the rack."""
    added = {"A": 100}
    add1 = write_sheets(tmp_path / "add1.xlsx", [("STOCK ADD", ["SKU", "QTY"], [["A", 100]])])
    done2 = P.write_removed(tmp_path / "r2.xlsx", added, {"A": 100}, {"A": 100}, "01-12-2026", P.DONE)
    days = [(date(2026, 12, 2), _Day({P.REMOVED: done2})), (date(2026, 12, 1), _Day({P.ADDED: add1}))]
    last = P.last_added(days)
    assert last[0] == date(2026, 12, 1)
    day, path = P.removed_since(days, last[0], tmp_path)
    assert day == date(2026, 12, 2) and P.read_removed(path)[3] is True
    # a removal of an older stock (another day) does not count
    other = P.write_removed(tmp_path / "r0.xlsx", added, {"A": 100}, {"A": 100}, "30-11-2026", P.DONE)
    assert P.removed_since([(date(2026, 12, 2), _Day({P.REMOVED: other})), *days[1:]], last[0], tmp_path) is None
    # a record that cannot be read stops the run
    with pytest.raises(RuntimeError, match="not read"):
        P.removed_since([(date(2026, 12, 2), _Day({P.REMOVED: None})), *days[1:]], last[0], tmp_path)


class _Drive(_Day):
    """A day folder whose files can be rewritten."""
    def __init__(self, folder, files=()):
        super().__init__(dict(files))
        self.folder = folder

    def put(self, path, _type):
        self.files[path.name] = (self.folder / path.name)
        self.files[path.name].write_bytes(path.read_bytes())


def _again(monkeypatch, tmp_path, o, day, wanted, dry=False):
    monkeypatch.setattr(P.clients, "omsguru", lambda: SimpleNamespace(set_warehouse=lambda w: None))
    work = tmp_path / "work"
    work.mkdir(exist_ok=True)
    args = SimpleNamespace(dry_run=dry, no_telegram=True)
    return P.change_today(args, P.rust_shadow.rec(), day, P.CHANGED in day.files, wanted, "1", "READY-STOCK", TODAY, work)


def _drive(tmp_path, added):
    folder = tmp_path / "drive"
    folder.mkdir()
    return _Drive(folder, {P.ADDED: P.write_added(folder / P.ADDED, added, {}, {})})


def test_a_list_changed_after_the_run_moves_only_the_difference(monkeypatch, tmp_path, capsys):
    """18 Dec 2026: SKUs set to 0 after the 10 AM run stayed at 100 on the portals."""
    o = Oms({"ZERO": 97, "LESS": 100, "SAME": 60, "GONE": 100, "MORE": 100, "BYHAND": 50, "OTHER": 7}).install(monkeypatch)
    day = _drive(tmp_path, {"ZERO": 100, "LESS": 100, "SAME": 100, "GONE": 100, "MORE": 100})
    wanted = {"ZERO": 0, "LESS": 30, "SAME": 100, "MORE": 120, "FRESH": 10, "BYHAND": 50}
    before = dict(o.rack)
    _again(monkeypatch, tmp_path, o, day, wanted, dry=True)
    assert o.rack == before and not o.sent and P.CHANGED not in day.files
    _again(monkeypatch, tmp_path, o, day, wanted)
    assert o.rack == {"ZERO": 0, "LESS": 30, "SAME": 60, "GONE": 0, "MORE": 120, "BYHAND": 50, "OTHER": 7, "FRESH": 10}
    assert P.read_list(day.files[P.ADDED]) == {"LESS": 30, "SAME": 100, "MORE": 120, "FRESH": 10, "BYHAND": 50}
    sent = len(o.sent)
    capsys.readouterr()
    _again(monkeypatch, tmp_path, o, day, wanted)
    assert len(o.sent) == sent and "Already done today" in capsys.readouterr().out


def test_a_change_broken_off_goes_on_without_removing_twice(monkeypatch, tmp_path):
    o = Oms({"A": 130, "B": 100}).install(monkeypatch)       # 30 of A are not the bot's
    day = _drive(tmp_path, {"A": 100, "B": 100})
    real, calls = P.remove, []

    def breaks(*a):
        real(*a)
        calls.append(1)
        raise RuntimeError("connection lost")
    monkeypatch.setattr(P, "remove", breaks)
    with pytest.raises(RuntimeError, match="lost"):
        _again(monkeypatch, tmp_path, o, day, {"A": 0, "B": 100})
    assert o.rack == {"A": 30, "B": 100} and P.read_list(day.files[P.ADDED])["A"] == 100
    monkeypatch.setattr(P, "remove", real)
    _again(monkeypatch, tmp_path, o, day, {"A": 0, "B": 100})
    assert o.rack == {"A": 30, "B": 100} and P.read_list(day.files[P.ADDED]) == {"B": 100} and len(o.sent) == 1


def test_a_list_replaced_whole_whose_add_failed_is_added_by_the_next_run(monkeypatch, tmp_path):
    o = Oms({"A": 100}).install(monkeypatch)
    day = _drive(tmp_path, {"A": 100})
    real = P.put_away
    monkeypatch.setattr(P, "put_away", lambda *a: (_ for _ in ()).throw(RuntimeError("no putaway")))
    with pytest.raises(RuntimeError, match="no putaway"):
        _again(monkeypatch, tmp_path, o, day, {"B": 100})
    assert P.read_list(day.files[P.ADDED], empty=True) == {} and o.rack == {"A": 0}
    monkeypatch.setattr(P, "put_away", real)
    _again(monkeypatch, tmp_path, o, day, {"B": 100})
    assert o.rack == {"A": 0, "B": 100} and P.read_list(day.files[P.ADDED]) == {"B": 100}
