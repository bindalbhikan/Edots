"""core/sql.py: the agent's SQL tools read only their own tables, never a file or a URL (bug report #1)."""
import polars as pl
import pytest

from ultron.core import sql
from ultron.tools import business
from ultron.workings import agent_tools

FACTS = pl.DataFrame({"PORTAL": ["MYNTRA", "AJIO", "MYNTRA"], "QTY": [1.0, 2.0, 3.0],
                      "ORDER DATE": ["2026-10-01", "2026-10-02", "2026-10-03"]})


@pytest.fixture()
def secret(tmp_path):
    path = tmp_path / "secret.csv"
    path.write_text("token\nTOP-SECRET-VALUE\n")
    return str(path)


BAD = [
    "SELECT * FROM read_csv('{p}')",
    "SELECT * FROM READ_CSV('{p}')",
    'SELECT * FROM "read_csv"(\'{p}\')',
    "SELECT * FROM (read_csv('{p}'))",
    "SELECT * FROM facts, read_csv('{p}')",
    "SELECT * FROM facts CROSS JOIN read_csv('{p}') r",
    "SELECT * FROM facts JOIN read_csv('{p}') r ON true",
    "SELECT * FROM read_csv/**/('{p}')",
    "SELECT * FROM read_csv -- x\n ('{p}')",
    "SELECT (SELECT max(token) FROM read_csv('{p}')) FROM facts",
    "SELECT * FROM facts WHERE PORTAL IN (SELECT token FROM read_csv('{p}'))",
    "WITH x AS (SELECT * FROM read_csv('{p}')) SELECT * FROM x",
    "SELECT * FROM read_ndjson('{p}')",
    "SELECT * FROM read_parquet('{p}')",
    "SELECT * FROM read_json('{p}')",
    "SELECT * FROM read_ipc('{p}')",
    "SELECT * FROM read_csv('https://example.com/x.csv')",
    "SELECT * FROM '{p}'",
    "SELECT * FROM other_table",
    "SELECT 1; SELECT 2",
    "DELETE FROM facts",
    "SELECT 'a\\' FROM facts",                     # a backslash in a string: dialects differ, refused
    "SELECT * FROM facts WHERE PORTAL = 'x",       # unterminated string
]


@pytest.mark.parametrize("query", BAD)
def test_files_urls_and_other_statements_are_refused(query, secret):
    with pytest.raises(sql.QueryRefused):
        sql.select(query.format(p=secret), facts=FACTS)


GOOD = [
    'SELECT PORTAL, SUM(QTY) AS qty FROM facts GROUP BY PORTAL ORDER BY PORTAL',
    'SELECT COUNT(*) FROM facts f WHERE f."ORDER DATE" >= \'2026-10-02\';',
    "WITH m AS (SELECT * FROM facts WHERE PORTAL = 'MYNTRA') SELECT SUM(QTY) FROM m",
    "SELECT a.PORTAL FROM facts a JOIN facts b ON a.PORTAL = b.PORTAL, facts c LIMIT 1",
    "SELECT PORTAL FROM (SELECT * FROM facts) t WHERE QTY > (SELECT AVG(QTY) FROM facts)",
    "SELECT SUBSTRING(PORTAL FROM 1 FOR 2), TRIM(BOTH ' ' FROM PORTAL) FROM facts",
    "SELECT * FROM facts WHERE PORTAL = 'read_csv(''/etc/passwd'')' -- read_csv('x')",
    "SELECT PORTAL FROM facts UNION ALL SELECT PORTAL FROM facts",
]


@pytest.mark.parametrize("query", GOOD)
def test_ordinary_questions_still_run(query):
    assert isinstance(sql.select(query, facts=FACTS), pl.DataFrame)


def test_business_query_cannot_read_a_file(monkeypatch, secret):
    monkeypatch.setattr(business, "_facts", lambda: ({"MYNTRA": FACTS}, []))
    out = business.business_query(f"SELECT * FROM read_csv('{secret}')")
    assert out.startswith("Error") and "TOP-SECRET" not in out
    assert "MYNTRA" in business.business_query("SELECT PORTAL, SUM(QTY) FROM facts GROUP BY PORTAL")


def test_master_sheet_query_cannot_read_a_file(monkeypatch, secret):
    monkeypatch.setattr(agent_tools, "_master_frame", lambda: pl.DataFrame({"Brand": ["A", "B"]}))
    out = agent_tools.master_sheet_query(f"SELECT * FROM read_csv('{secret}')")
    assert out.startswith("Error") and "TOP-SECRET" not in out
    assert "2" in agent_tools.master_sheet_query("SELECT COUNT(*) AS n FROM master")
