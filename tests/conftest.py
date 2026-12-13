"""Tests write their results into a folder of their own, never the user's data folder (ultron/core/paths.py)."""
import os
import tempfile

os.environ.setdefault("ULTRON_OUTPUT", tempfile.mkdtemp(prefix="ultron_test_output_"))

import pytest  # noqa: E402

# The seller's ids are settings, never in the repo (tests/test_no_ids_in_repo.py): tests run with made-up ones.
FAKE_SETTINGS = {
    "AJIO_POB_IDS": "POB0000001,POB0000002", "AJIO_STORE_NAMES": "POB0000001=Store One,POB0000002=Store Two",
    "AJIO_SAP_ID": "000000", "AJIO_CONTACT_NO": "0000000000",
    "AJIO_PICKUP_FORM_URL": "https://forms.example.invalid/responses",
    "AJIO_PICKUP_FORM_QUESTIONS": "seller=q1,pob=q2,contact=q3,issue=q4,courier=q5,since=q6",
    "ERP_API_URL": "https://erp.example.invalid/api", "ERP_COMPANY_ID": "1", "ERP_COMPANY_YEAR_ID": "1",
    "ERP_BRANCH_ID": "1", "STOCK_UPDATE_WAREHOUSE": "1",
}


@pytest.fixture(autouse=True)
def _fake_seller_settings(monkeypatch):
    for name, value in FAKE_SETTINGS.items():
        monkeypatch.setenv(name, value)
