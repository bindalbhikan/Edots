"""The eDots app for Android goes out (.github/workflows/phone-app.yml, on main, after its trial on an emulator).

    python scripts/github/phone_app.py eDots.apk

The app's own update first (app API, R2: the dashboard's /app gives the same file), then Drive AGENT WORK/EDOTS APP with the
installer for a Windows PC, then one Telegram note. Its signing key: scripts/github/android_app.py keystore.
"""
from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "src"))

from app_updates import publish_updates  # noqa: E402

from edots.workings.core import telegram  # noqa: E402
from edots.workings.core.config import agent_work_id, env  # noqa: E402
from edots.workings.core.drive import DriveFolder  # noqa: E402

FOLDER = "EDOTS APP"


def main(apk: Path) -> None:
    version = env("APP_VERSION")
    publish_updates({"eDots.apk": apk}, api=env("APP_UPDATES_API").rstrip("/"), token=env("DASHBOARD_TOKEN"),
                    version=version, build=int(env("BUILD_NUMBER")))
    drive = DriveFolder(agent_work_id()).subfolder(FOLDER, create=True)
    app = drive.put(apk, "application/vnd.android.package-archive")
    # an app that reads SMS is installed from a PC over USB the first time: Google Play Protect blocks it from a link in India
    installer = drive.put(ROOT / "scripts" / "phone" / "install-edots.bat", "text/plain")
    print(f"{apk.name} and the installer: uploaded to AGENT WORK/{FOLDER}")
    if env("TELEGRAM_BOT_TOKEN") and env("TELEGRAM_CHAT_ID"):
        view = "https://drive.google.com/file/d/{}/view"
        telegram.send(f"📲 <b>eDots app {version} for Android is ready</b>\nA phone that has the app: open it and press Update.\n\n"
                      f"• <b>A new phone</b>, from a Windows PC over USB:\n{view.format(installer)}\n\n• <b>The app itself</b>\n{view.format(app)}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(Path(sys.argv[1]))
