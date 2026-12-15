from ultron.workings.business_report.pipeline import NAME
from ultron.workings.portals.myntra import ACCOUNTS
from ultron.workings.return_analysis import engine, yearly


def test_all_active_accounts_reach_monthly_and_yearly_reports():
    for account in ACCOUNTS:
        label = f"MYNTRA {account}"
        match = NAME.match(f"{label} RETURN REPORT DEC-26 PARTIAL.csv")
        assert match and match["acc"] == account and match["partial"]
        assert account in engine.MYNTRA_ACCOUNTS
        assert label in yearly.PORTALS
