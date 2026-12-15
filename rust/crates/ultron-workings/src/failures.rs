//! Known failure causes (workings/core/failures.py): what an error text means and the one thing the owner does
//! about it. Same table, same order (the first pattern that matches wins), case-insensitive like Python's re.I.

use std::sync::LazyLock;

use regex::Regex;

/// What an error means: (portal, cause, what to do, stays broken until the owner acts, running again is enough).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cause {
    pub portal: String,
    pub cause: String,
    pub todo: String,
    pub owner: bool,
    pub again: bool,
}

/// (pattern, portal, cause, todo, owner, again), as in failures.py KNOWN.
const KNOWN: [(&str, &str, &str, &str, bool, bool); 16] = [
    (
        r"Myntra Ads (login ended|boot call has no user)|no Myntra Ads login saved",
        "Myntra Ads",
        "The Myntra Ads login has ended",
        "Sign in at advertising.myntra.com in Chrome, copy the Cookie header of an API call, then run python scripts/myntra/myntra_session.py ADS on the PC",
        true,
        false,
    ),
    (
        r"OMSGuru's Myntra API token for (\w+) expired|OMSGuru channel \S+ \((\w+)\) holds no Myntra API token",
        "Myntra Seller API",
        "OMSGuru's Myntra API token for {account} has run out",
        "Reconnect the {account} Myntra channel in OMSGuru (its channel settings), so OMSGuru gets a new token",
        true,
        false,
    ),
    (
        r"no (MAIN|DBCC|FMCC|EXIM|PPMP) session saved",
        "Myntra {account}",
        "No Myntra login is saved for {account}",
        "Sign in to that Myntra partner account in Chrome, then run python scripts/myntra/myntra_session.py {account} on the PC",
        true,
        false,
    ),
    (
        r"no Myntra session saved|Myntra session JSON not understood|SessionExpired: portal|portal answered HTTP \d+[^\n]*logged out",
        "Myntra",
        "A Myntra partner portal login has ended",
        "Sign in to that Myntra partner account in Chrome, then run python scripts/myntra/myntra_session.py <ACCOUNT> on the PC (Telegram: Myntra > Login check says which account)",
        true,
        false,
    ),
    (
        r"Session expired / not logged in|Got the login page instead of the order page",
        "OMSGuru",
        "OMSGuru logged the bot out during the run",
        "Run it again (report runs are started again once by the watcher by themselves)",
        false,
        true,
    ),
    (
        r"OMSGuru login failed",
        "OMSGuru",
        "OMSGuru refused the bot's login",
        "Check that OMSGURU_EMAIL / OMSGURU_PASSWORD / OMSGURU_OTP (GitHub secrets and .env) still work on the site",
        true,
        false,
    ),
    (
        r"AJIO login rejected",
        "AJIO",
        "AJIO refused the bot's login",
        "Check that AJIO_USERNAME / AJIO_PASSWORD (GitHub secrets and .env) still work on seller.ajio.com",
        true,
        false,
    ),
    (
        r"AJIO login (did not create a session|callback answered HTTP 5\d\d|page not found)",
        "AJIO",
        "AJIO's sign-in page failed for a moment",
        "Run it again (report runs are started again once by the watcher by themselves)",
        false,
        true,
    ),
    (
        r"Flipkart login failed: HTTP 5\d\d",
        "Flipkart",
        "Flipkart's sign-in page failed for a moment",
        "Run it again (report runs are started again once by the watcher by themselves)",
        false,
        true,
    ),
    (
        r"Flipkart login failed",
        "Flipkart",
        "Flipkart refused the bot's login",
        "Check that FLIPKART_EMAIL / FLIPKART_PASSWORD (GitHub secrets and .env) still work on Seller Hub",
        true,
        false,
    ),
    (
        r"SRM login failed",
        "AJIO SRM",
        "SRM refused the bot's login",
        "Check that SRM_USERNAME / SRM_PASSWORD (GitHub secrets and .env) still work on the SRM site",
        true,
        false,
    ),
    (
        r"ERP login now asks for an OTP",
        "ERP",
        "The ERP login now asks for an OTP, which the bot cannot answer",
        "Turn off the OTP for the bot's ERP user, or give the bot a user without one",
        true,
        false,
    ),
    (
        r"ERP login failed",
        "ERP",
        "The ERP refused the bot's login",
        "Check that ERP_USERNAME / ERP_PASSWORD / ERP_USER_TOKEN (GitHub secrets and .env) still work",
        true,
        false,
    ),
    (
        r"Slikk token refused|no Slikk login",
        "Slikk",
        "The Slikk login has ended and no new one could be made",
        "Check that SLIKK_MOBILE is set and the ULTRON app's SMS only mode is on, so the code reaches the sheet",
        true,
        false,
    ),
    (
        r"(?-i:\b([A-Z][A-Z0-9_]+_[A-Z0-9_]+(?: / [A-Z][A-Z0-9_]+)*) not set\b)",
        "",
        "A setting the run needs is missing: {account}",
        "Add {account} as a GitHub secret (and to .env on the PC)",
        true,
        false,
    ),
    (
        r"stopped after RUN_TIMEOUT|The job (running on runner .* )?has exceeded the maximum execution time",
        "",
        "The run took longer than its time limit and was stopped",
        "Look at what slowed it (the run's log); if the work simply grew, raise the workflow's time limit",
        true,
        false,
    ),
];

static PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    KNOWN
        .iter()
        .map(|k| Regex::new(&format!("(?i){}", k.0)).expect("failures.py pattern"))
        .collect()
});

/// `explain`: the known cause of an error text, {account} filled in with the pattern's first group that matched.
pub fn explain(text: &str) -> Option<Cause> {
    for (k, re) in KNOWN.iter().zip(PATTERNS.iter()) {
        let Some(m) = re.captures(text) else { continue };
        let account = m
            .iter()
            .skip(1)
            .flatten()
            .map(|g| g.as_str())
            .find(|g| !g.is_empty())
            .unwrap_or("");
        return Some(Cause {
            portal: k.1.replace("{account}", account),
            cause: k.2.replace("{account}", account),
            todo: k.3.replace("{account}", account),
            owner: k.4,
            again: k.5,
        });
    }
    None
}

/// `hint`: one line for the run watcher; "" when the cause is not known.
pub fn hint(text: &str) -> String {
    match explain(text) {
        None => String::new(),
        Some(c) => format!(
            "Known cause: {}. What to do: {}.{}",
            c.cause,
            c.todo,
            if c.again { " Running it again is enough." } else { "" }
        ),
    }
}
