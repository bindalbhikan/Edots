from datetime import datetime
from xml.etree import ElementTree
from zipfile import ZipFile

from python_calamine import CalamineWorkbook

from edots.workings.flipkart_price.calculator import group_key, point, reverse_prices, settlement, write_workbook


def test_mixed_listing_uses_selected_national_fees_and_settlement():
    def split(profile, extra, payout):
        fees = [{"feeKey": "platform_fee", "nationalValue": "60.48"}]
        if extra:
            fees.append({"feeKey": "pick_and_pack_fee", "nationalValue": str(extra)})
        return {"fulfilment_type": profile, "national": {"settlement_value": payout},
                "settlement_calculator": {"feeGroups": fees, "tcs": {"national": 2.06}}}

    answer = {"selling_price": 500, "seller_price": 432, "customer_logistics_fee": 68,
              "settlement_value": 350, "zone_level_splits": [
                  split("NON_FBF", 0, 358), split("FBF", 14, 342)]}
    for profile, expected in (("NON_FBF", 358), ("FBF", 342)):
        fees = point(answer, profile)
        assert fees["settlement"] == settlement(500, fees) == expected
    answer["zone_level_splits"].pop()
    assert point(answer, "FBF") is None


def test_reverse_uses_lowest_quoted_sp_that_reaches_tp_across_fee_jumps():
    payouts = {500: 358, 501: 342, 520: 359, 523: 362}
    prices = reverse_prices(payouts)
    assert prices[358:363] == [500, 520, 523, 523, 523]
    assert len(prices) == 363

def test_both_dropdowns_cache_profile_quotes_and_omit_missing_profiles(tmp_path):
    pack = (0.2, 20, 10, 2)
    base = group_key("Brand", "Dress", pack)
    params, info = [], {}
    for profile, payout, fixed in (("FBF", 342, 14), ("NON_FBF", 358, 0)):
        key = base + "|" + profile
        params.append({"Key": key, "SP from": 0, "SP to": 99999, "CLF": 68, "Commission %": 0.14,
                       "Fixed fee": fixed, "Collection fee": 0, "Shipping fee": 0})
        info[key] = {"brand": "Brand", "category": "Dress", "listings": 1, "package": str(pack),
                     "payouts": {500: payout, 520: payout + 16}}
    row = {"Profile": "FBF", "Package": pack, "Brand": "Brand", "Category": "Dress", "FSN": "test",
           "SKU": "sample", "MRP": 2000, "Current SP": 500, "Final TP": 358, "Current settlement": 350,
           "Settlement by Flipkart": 350, "SP by Flipkart": 510, "Flipkart status": "OK"}
    rows = [row, dict(row, Profile="NON_FBF"), dict(row, Package=(1, 2, 3, 4))]
    path = tmp_path / "profiles.xlsx"
    write_workbook(path, datetime(2026, 12, 2), "test", params, [], {}, rows, rows, info)
    with CalamineWorkbook.from_path(path) as workbook:
        for name, column, expected in (("TP TO SP", "SP", [520, 500, ""]),
                                       ("SP TO TP", "Payout", [342, 358, ""])):
            headers, *data = workbook.get_sheet_by_name(name).to_python()
            assert [r[headers.index(column)] for r in data] == expected
    with ZipFile(path) as archive:
        for sheet, col in ((2, "G"), (3, "E")):
            xml = ElementTree.fromstring(archive.read(f"xl/worksheets/sheet{sheet}.xml"))
            validations = xml.findall(".//{*}dataValidation")
            assert {v.get("sqref") for v in validations} == {col + "2", col + "3"}
            assert all(v.findtext("{*}formula1") == '"NON_FBF,FBF"' for v in validations)
