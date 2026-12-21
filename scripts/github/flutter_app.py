"""The eDots app's builds on GitHub (.github/workflows/flutter-app.yml), kept in Drive AGENT WORK/EDOTS APP.

    python scripts/github/flutter_app.py publish <dir>    every file of <dir> (the APK, the Windows / macOS / Linux
                                                          packages) to Drive, each updated in place under its
                                                          fixed name, then one Telegram note with the links

The Android signing key is eDots' own (scripts/github/android_app.py keystore), so the app
always installs over the one on the phone. The files stay in the owner's Drive, never in this public repo.
"""
from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "src"))

from edots.workings.core.config import agent_work_id, env  # noqa: E402
from edots.workings.core.drive import DriveFolder  # noqa: E402

FOLDER = "EDOTS APP"
# file -> (label, Drive mime type), in the order of the Telegram note
FILES = {
    "eDots.apk": ("Android", "application/vnd.android.package-archive"),
    "eDots-Windows.zip": ("Windows (unzip, run eDots.exe)", "application/zip"),
    "eDots-macOS.zip": ("macOS (unzip, open eDots; first time: right-click, Open)", "application/zip"),
    "eDots-Linux.tar.gz": ("Linux (untar, run bundle/eDots)", "application/gzip"),
}


def publish(folder_path: Path) -> None:
    found = {f.name: f for f in folder_path.rglob("*") if f.is_file()} if folder_path.is_dir() else {}
    found = {name: f for name, f in found.items() if name in FILES}
    missing = [name for name in FILES if name not in found]
    version = env("APP_VERSION", "?")
    if not found:                        # nothing built: say so, never "built"
        run = ""
        if env("GITHUB_RUN_ID"):
            run = (f"{env('GITHUB_SERVER_URL', 'https://github.com')}/{env('GITHUB_REPOSITORY')}"
                   f"/actions/runs/{env('GITHUB_RUN_ID')}")
        print("not built: every platform")
        if env("TELEGRAM_BOT_TOKEN") and env("TELEGRAM_CHAT_ID"):
            from edots.workings.core import telegram
            telegram.send(f"⚠️ <b>eDots app {version} build failed</b>\nNo platform was built"
                          + " (the app checks or every build failed)."
                          + (f"\n{run}" if run else ""))
        sys.exit(1)
    drive = DriveFolder(agent_work_id()).subfolder(FOLDER, create=True)
    lines = []
    for name, (label, mime) in FILES.items():
        if name in found:
            file_id = drive.put(found[name], mime)
            link = f"https://drive.google.com/file/d/{file_id}/view"
            print(f"{name}: uploaded to AGENT WORK/{FOLDER}")
            lines.append(f"• <b>{label}</b>\n{link}")
    # the one-click PC installer (scripts/phone/install-edots.bat): an app that reads SMS installs from a PC over
    # USB, since Google Play Protect blocks it from a link in India (21 Dec 2026)
    if "eDots.apk" in found:
        installer = ROOT / "scripts" / "phone" / "install-edots.bat"
        file_id = drive.put(installer, "text/plain")
        print(f"{installer.name}: uploaded to AGENT WORK/{FOLDER}")
        lines.append("• <b>Android, first install from a Windows PC</b> (USB; then the app updates itself)\n"
                     f"https://drive.google.com/file/d/{file_id}/view")
    for name in missing:                 # a build that failed is named, never silently left out
        lines.append(f"• {FILES[name][0]}: <i>not built this time</i>")
    if env("TELEGRAM_BOT_TOKEN") and env("TELEGRAM_CHAT_ID"):
        from edots.workings.core import telegram
        telegram.send(f"📲 <b>eDots app {version} built</b>\n<i>AGENT WORK/{FOLDER}</i>\n\n" + "\n\n".join(lines)
                      + "\n\nAndroid: a new phone installs eDots from a Windows PC with install-edots.bat; after that it updates itself.")
    if missing:
        print("not built:", ", ".join(missing))
    if env("APP_UPDATES_API") and env("DASHBOARD_TOKEN"):
        from app_updates import publish_updates
        publish_updates(found, api=env("APP_UPDATES_API").rstrip("/"), token=env("DASHBOARD_TOKEN"),
                        version=version, build=int(env("BUILD_NUMBER")))



if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] != "publish":
        sys.exit(__doc__)
    publish(Path(sys.argv[2]))
