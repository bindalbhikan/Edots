"""Pictures of the dashboard's page with sample data, to look at before a change goes live (scripts/dashboard/README.md).

    python scripts/dashboard/look.py OUT "name|path|WIDTHxHEIGHT[ dark][|button > button]" ...

One picture per item, its buttons pressed first; a page wider than the screen is named. Only our own page on this computer
is opened, never a portal."""
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from patchright.sync_api import sync_playwright

PAGE = "http://localhost:5199"


def picture(out: Path, item: str) -> str:
    name, path, size, *rest = item.split("|")
    width, height = map(int, size.split()[0].split("x"))
    presses = [b.strip() for b in rest[0].split(">")] if rest else []
    try:
        with sync_playwright() as p:
            browser = p.chromium.launch()
            page = browser.new_context(viewport={"width": width, "height": height},
                                       color_scheme="dark" if "dark" in size else "light").new_page()
            page.set_default_timeout(8000)
            page.goto(PAGE + path, wait_until="networkidle")
            for button in filter(None, presses):
                page.get_by_role("button", name=button, exact=True).first.click()
                page.wait_for_timeout(500)
            page.wait_for_timeout(300)
            page.screenshot(path=str(out / f"{name}.png"), full_page=not presses)
            wide = page.evaluate("document.documentElement.scrollWidth - innerWidth")
            browser.close()
        return f"{name}: " + (f"too wide by {wide} px" if wide > 0 else "fits")
    except Exception as exc:        # one page that does not open must not hide the others
        return f"{name}: {str(exc).splitlines()[0]}"


def main() -> int:
    if len(sys.argv) < 3:
        print(__doc__)
        return 2
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    with ThreadPoolExecutor(4) as pool:
        lines = list(pool.map(lambda item: picture(out, item), sys.argv[2:]))
    print("\n".join(lines))
    return int(any(not line.endswith(": fits") for line in lines))


if __name__ == "__main__":
    raise SystemExit(main())
