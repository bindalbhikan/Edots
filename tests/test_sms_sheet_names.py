"""services/sms_sheet/Code.gs, run in Node: the portal names it writes into the team's Daily OTP sheet."""
import json
import shutil
import subprocess
from pathlib import Path

import pytest

CODE = Path(__file__).resolve().parents[1] / "services" / "sms_sheet" / "Code.gs"
HEAD = "const PropertiesService = {getScriptProperties: () => ({getProperty: () => ''})};\n"
SHEET = """
const cells = %s;
const sheet = {getLastRow: () => cells.length + 1,
  getRange: (r, c, n, w) => ({getDisplayValues: () => cells.slice(r - 2, r - 2 + n), getNotes: () => cells.map(() => ['', '', '', '', '', ''])})};
"""


def js(expr: str, before: str = ""):
    if not shutil.which("node"):
        pytest.skip("Node is not installed")
    code = HEAD + CODE.read_text("utf-8") + before + f"\nconsole.log(JSON.stringify({expr}));"
    done = subprocess.run(["node", "-"], input=code, capture_output=True, text=True, encoding="utf-8", timeout=60, check=True)
    return json.loads(done.stdout)


def test_names_are_those_of_the_sheets_own_list():
    pairs = [["AMAZONCRETURNS", "Delhivery"], ["RELIANCE AJIO", "Shadowfax"], ["Nykaa Fashion", "Delhivery"],
             ["MEESHO", "Xpressbees"], ["Flipkart", "Ekart"]]
    assert js(f"{json.dumps(pairs)}.map(([c, k]) => sheetPortal(portalOf(c), k))") == [
        "Amazon", "Ajio_Shadowfax", "Nykaa_Delivery", "Meesho_Xpressbess", "Flipkart"]


def test_unread_pod_takes_the_portal_of_a_known_account_only():
    known, other = "Dear Fashfun_DV00.., 3 return attempted.", "Dear Someone_01, 3 return attempted."
    ask = [[known, "Xpressbees", "RETURN"], [known, "Xpressbees", "PICKUP"], [known, "Shadowfax", "RETURN"], [other, "Xpressbees", "RETURN"]]
    assert js(f"{json.dumps(ask)}.map(([b, courier, status]) => accountPortal(b, {{courier, status}}))") == ["Ajio", "", "", ""]


def test_a_row_that_moved_is_found_again_before_it_is_changed():
    a, b, c = (["22-12-2026", p, "1", code, "RETURN", "X"] for p, code in (("Ajio_Shadowfax", "1111"), ("Amazon", "2222"), ("Flipkart", "3333")))
    # rows as read: a, b; now a new row stands above them, and later b is gone
    assert js(f"[rowNow(sheet, {json.dumps([a, b])}, 0), rowNow(sheet, {json.dumps([a, b])}, 1)]", SHEET % json.dumps([c, a, b])) == [3, 4]
    assert js(f"rowNow(sheet, {json.dumps([a, b])}, 1)", SHEET % json.dumps([c, a])) == 0
