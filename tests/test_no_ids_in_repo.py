"""The repo is public: no Drive file or folder id, and none of the seller's own ids (AJIO POB ids, phone numbers,
a Microsoft Forms address or its question ids, the ERP's company ids, a default id behind a setting) in the code or
the docs: they are settings (GitHub secrets / .env)."""
import re
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DRIVE_ID = re.compile(r"""['"]1[A-Za-z0-9_-]{30,}['"]""")
SELLER_IDS = {
    "AJIO POB id": re.compile(r"\bDV\d{8}\b"),
    "phone number": re.compile(r"""(?<![\w.])(?:\+91[- ]?)?[6-9]\d{9}(?![\w.])"""),
    "Microsoft Forms address": re.compile(r"forms\.(?:cloud\.)?(?:office\.com|microsoft(?:\.com)?)/formapi", re.I),
    "Microsoft Forms question id": re.compile(r"""['"]r[0-9a-f]{32}['"]"""),
    "ERP address": re.compile(r"/DigiBizzErp\w*Api\b", re.I),
    "ERP company id": re.compile(r"""['"]key['"]\s*:\s*['"](?:companyId|companyYearId|officeBranchId)['"]\s*,\s*['"]value['"]\s*:\s*\d"""),
    "default id behind a setting": re.compile(
        r"""\benv\(\s*['"][A-Z0-9_]*(?:_IDS?|WAREHOUSE|CONTACT(?:_NO)?|PHONE|SAP_ID|POB)['"]\s*,\s*['"][^'"]+['"]"""),
}


def tracked(*where: str) -> list[str]:
    return subprocess.run(["git", "ls-files", *where], cwd=ROOT, capture_output=True, text=True, check=True).stdout.splitlines()


class NoDriveIds(unittest.TestCase):
    def test_tracked_code_holds_no_drive_id(self):
        names = tracked("src", "scripts", "worker", "services/sms_sheet", ".github")
        hits = []
        for name in names:
            path = ROOT / name
            if path.suffix in (".py", ".js", ".gs", ".toml", ".yml", ".sh") and path.is_file():
                hits += [name for line in path.read_text(encoding="utf-8", errors="replace").splitlines() if DRIVE_ID.search(line)]
        self.assertEqual(hits, [])


class NoSellerIds(unittest.TestCase):
    def test_tracked_code_and_docs_hold_no_seller_id(self):
        names = tracked("src", "scripts", "worker", "services", "apps", ".github", "docs", "deploy", "*.md", "*.toml",
                        ".env.example", "tracking_config.json")
        hits = []
        for name in dict.fromkeys(names):
            path = ROOT / name
            if path.suffix not in (".py", ".js", ".ts", ".gs", ".toml", ".yml", ".yaml", ".sh", ".md", ".json", ".example",
                                   ".dart", ".kt", ".html") or not path.is_file():
                continue
            for n, line in enumerate(path.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
                hits += [f"{name}:{n}: {kind}" for kind, rx in SELLER_IDS.items() if rx.search(line)]
        self.assertEqual(hits, [])

    def test_the_patterns_catch_what_they_are_for(self):
        for kind, text in (("AJIO POB id", 'POB_IDS = ("DV12345678",)'), ("phone number", 'CONTACT = "9123456789"'),
                           ("phone number", "call +91 9123456789"),
                           ("Microsoft Forms address", "https://forms.cloud.microsoft/formapi/api/x"),
                           ("Microsoft Forms question id", 'Q = "r' + "0" * 32 + '"'),
                           ("ERP company id", '{"key": "companyYearId", "value": 7}'),
                           ("ERP address", "https://erp.example/DigiBizzErpSellerApi/api"),
                           ("default id behind a setting", 'env("STOCK_UPDATE_WAREHOUSE", "12345")'),
                           ("default id behind a setting", "env('POB_ID', 'X')")):
            self.assertTrue(SELLER_IDS[kind].search(text), (kind, text))
        for text in ("timestamp 1733900000", "order 6123456789012", "v1.9123456789", 'env("TRACK_DAYS", "15")'):
            self.assertFalse(any(rx.search(text) for rx in SELLER_IDS.values()), text)


if __name__ == "__main__":
    unittest.main()
