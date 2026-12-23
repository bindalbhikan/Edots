// Before the first paint: the light or dark look chosen in Settings (else the device's own).
try {
  const theme = localStorage.getItem('edots-theme');
  if (theme === 'light' || theme === 'dark') document.documentElement.dataset.theme = theme;
} catch { /* storage is off: the device's own look */ }
