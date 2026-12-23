# Myntra courier OTP — `python run.py myntra-otp [--retry]`

**When**: 11 AM IST daily, and again at 11:40 AM with `--retry` (worker cron, `SCHEDULE` in
`worker/src/worker.js`; `myntra-otp.yml`). By hand: the menu (Myntra > Courier OTP) or `/myntraotp`.

* Reads today's PICKUP and RETURN one-time codes of the TLPL, MMRJ, BOAT and EXIM warehouses from the
  Myntra partner portal's Orders > OTC page, with the saved portal sessions (worker KV):
  TLPL = MAIN 46148, MMRJ = DBCC 50829, BOAT = FMCC 56765, EXIM = EXIM 107530 (`MYNTRA_OTP_SITES`, code:account:warehouse).
* Sends them to Telegram and adds them to the team's "Daily OTP 2026" Google Sheet
  (`MYNTRA_OTP_SHEET_ID`): DATE, PORTAL (with `_EK` / `_FL` suffix, e.g. `Myntra_Main_TLPL_EK`, `Myntra_Exim_EK`),
  COUNT (filled in by hand), OTP, STATUS (PICKUP / RETURN), Name (`MYNTRA_OTP_NAME`, `Bhikan`).
  A code the sheet already has for that date, portal and status is not added again. Codes are never written to the log.
  The daily sale report (`sale`) reads the sheet's RETURN rows (COUNT) into SALE REPORT.xlsx's RETURN column.
* A courier with no trip today has no code ("-"): normal, not an error.
* `--retry` (11:40 AM): a courier often has no trip yet at 11 AM, so the codes are read again;
  Telegram hears only when there is a code the sheet did not have (or no code of today at all).
* Failures: a logged-out account ("session expired") needs a new login (Connect beside it on the dashboard,
  `docs/apps/portal-logins.md`); one account failing does not stop the others.
  EXIM (BINDAL EXIM, partner 109704) joined on 23 Nov 2026 (`portals/myntra.py` `ACCOUNTS`), its login saved that day.
* **Rust shadow** (14 Dec 2026, `rust/docs/myntra.md`): the run records the codes as read, the OTP sheet as read and its answers (`output/shadow/myntra-otp/bundle.json`, `MYNTRA_SHADOW`, on); the prebuilt Rust `edots-ops` reruns the sheet rows, the 11:40 AM send decision and the message on them and compares. It sends nothing and never fails the run; the
  public log shows counts only, the differences are in the encrypted output.
