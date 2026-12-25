# Look at the dashboard before it goes live

Both scripts open only our own page with its sample data (`dashboard/web/dev/mock.ts`), never a portal. Start the page once and
leave it running:

```
cd dashboard
npm ci
npx vite --port 5199 --strictPort
```

## Pictures: `look.py`

```
python scripts/dashboard/look.py shots "today|/|1366x900" "today-phone|/|390x844 dark" "phones|/settings/phones|1366x900"
```

`name|path|size`, with ` dark` after the size for the dark look and `|button > button` for what to press first. Keep the
pictures out of the project folder.

## Icons: `icons.py`

`python scripts/dashboard/icons.py` draws the PNG icons of the dashboard and the add-on from the mark in `favicon.svg`.

## Logos of the portals: `portal_logo.py`

`python scripts/dashboard/portal_logo.py <mark.png> "#rrggbb" <portal id>` puts a portal's mark (see-through around it, no words) on
its tile, `dashboard/web/portals/<portal id>.png`: the same square and the same size to the eye as all the others.

## Connect in a real browser: `try_connect.py`

The add-on (`dashboard/web/public/connect`) signs in to a made-up Myntra on this computer (`docs/apps/portal-logins.md`). Run
all of them after a change to the add-on; `page` also after a change to the Connect sheet, and it needs the page from above:

```
python scripts/dashboard/try_connect.py page
python scripts/dashboard/try_connect.py once        (twice | slow | never | unseen | other)
```

Each ends with "as it should be" or "WRONG".
