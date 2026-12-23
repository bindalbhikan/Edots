// eDots Connect (docs/apps/portal-logins.md). The eDots page asks it to sign in to a portal: it opens the portal's own
// sign-in page in a private window, the person signs in there themselves, and it hands that login to the page that asked.
// It never sees or keeps a password, reads nothing before it is asked, and reaches only the portals named in manifest.json
// (there with *://, not https://: Chrome hides a cookie without the "Secure" mark, like Myntra's login, from an add-on that
// may only read https).
const HOME = chrome.runtime.getManifest().externally_connectable.matches[0].slice(0, -1);
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

chrome.action.onClicked.addListener(() => chrome.tabs.create({ url: `${HOME}settings/connections` }));

// Is it there, and may it open private windows? (Chrome asks the person for that: "Allow in Incognito".)
chrome.runtime.onMessageExternal.addListener((asked, _from, answer) => {
  if (asked?.do !== "hello") return false;
  chrome.extension.isAllowedIncognitoAccess((allowed) => answer({ version: chrome.runtime.getManifest().version, allowed }));
  return true;
});

// One sign-in per connection of the page. What it says: {at: "open"}, then {at: "in", seller, cookies}, {at: "closed"} (the
// person closed the window) or {at: "failed", why}.
chrome.runtime.onConnectExternal.addListener((port) => {
  const job = { left: false };
  port.onDisconnect.addListener(() => { job.left = true; });
  port.onMessage.addListener((asked) => {
    if (asked?.do !== "sign-in" || job.started) return;       // "still here" only keeps this worker awake
    job.started = true;
    signIn(asked.portal, job, (said) => { if (!job.left) port.postMessage(said); })
      .catch((error) => { if (!job.left) port.postMessage({ at: "failed", why: String(error?.message || error).slice(0, 200) }); });
  });
});

// portal: open (the sign-in page), cookies (the address whose cookies are the login), need (their names), who ({from: the page
// it is asked on, url, headers, find: patterns whose first group is the seller's number}).
async function signIn(portal, job, say) {
  const window = await chrome.windows.create({ url: "about:blank", incognito: true, type: "popup", width: 1080, height: 800, focused: true });
  const tab = window.tabs[0].id, stores = await chrome.cookies.getAllCookieStores(), storeId = stores.find((s) => s.tabIds.includes(tab))?.id;
  if (!storeId) throw new Error("the private window has no store of its own");
  // another private window may still hold a login of this portal; it is only put aside here, the portal is not signed out
  const clear = async () => {
    for (const url of [portal.open, portal.cookies]) {
      for (const c of await chrome.cookies.getAll({ url, storeId, partitionKey: {} })) {
        await chrome.cookies.remove({ url: `https://${c.domain.replace(/^\./, "")}${c.path}`, name: c.name, storeId, ...(c.partitionKey ? { partitionKey: c.partitionKey } : {}) });
      }
    }
  };
  await clear();
  await chrome.tabs.update(tab, { url: portal.open });
  say({ at: "open" });
  let looks = 0, unseen = 0;
  try {
    while (!job.left) {
      await sleep(1000);
      const tabs = await chrome.tabs.query({ windowId: window.id });
      if (!tabs.length) return say({ at: "closed" });
      const have = await chrome.cookies.getAll({ url: portal.cookies, storeId, partitionKey: {} });
      const missing = portal.need.filter((name) => !have.some((c) => c.name === name && c.value));
      // Without these cookies nobody is in yet, as a rule. The portal is still asked now and then: someone who is in while
      // their login cannot be seen would otherwise wait for ever, without a word.
      if (missing.length && !unseen && ++looks % 10) continue;
      const seller = await whose(portal.who, tabs);
      if (!seller) { unseen = 0; continue; }                 // not on the portal's page yet, or it does not answer yet
      if (missing.length) {
        if (++unseen < 3) continue;                          // they may have come in just now: look again first
        throw new Error(`You are signed in, but this browser does not show the add-on that login (${missing.join(", ")}).`);
      }
      say({ at: "in", seller, cookies: have.map(({ name, value, domain, path, httpOnly, secure, expirationDate }) => ({ name, value, domain, path, httpOnly, secure, expires: expirationDate ?? null })) });
      return;
    }
  } finally {
    // however it ended, nothing here goes on using that login; the window may be closed already
    await clear().catch(() => {});
    await chrome.windows.remove(window.id).catch(() => {});
  }
}

// The portal says itself who is signed in, asked from its own page as that page asks it.
async function whose(who, tabs) {
  const tab = tabs.find((t) => t.url && new URL(t.url).origin === who.from && t.status === "complete");
  if (!tab) return "";
  const [{ result = "" } = {}] = await chrome.scripting.executeScript({ target: { tabId: tab.id }, args: [who.url, who.headers || {}],
    func: async (url, headers) => { try { const r = await fetch(url, { headers, credentials: "include" }); return r.ok ? await r.text() : ""; } catch { return ""; } } }).catch(() => []);
  for (const find of who.find) {
    const m = new RegExp(find).exec(result || "");
    if (m) return m[1] || "yes";
  }
  return "";
}
