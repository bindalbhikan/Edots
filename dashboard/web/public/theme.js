// Before the first paint: the light or dark look chosen in Settings (else the device's own).
try {
  const theme = localStorage.getItem('edots-theme');
  if (theme === 'light' || theme === 'dark') document.documentElement.dataset.theme = theme;
} catch { /* storage is off: the device's own look */ }

// A script or style that is not there yet (a new version is spreading): load the page again, three times at the most.
addEventListener('error', function (e) {
  var at = e.target && (e.target.src || e.target.href), key = 'edots-again', n = 0;
  if (!at || at.indexOf(location.origin + '/assets/') !== 0) return;
  try { n = Number(sessionStorage.getItem(key)) || 0; sessionStorage.setItem(key, String(n + 1)); } catch (_) { return; }
  if (n < 3) setTimeout(function () { location.reload(); }, 3000);
}, true);
addEventListener('load', function () {
  setTimeout(function () { if (document.getElementById('root').childElementCount) try { sessionStorage.removeItem('edots-again'); } catch (_) { /* nothing kept */ } }, 3000);
});
