# Site 0.4.1 follow-up

The main branch already contained the 0.4.1 landing, logo and updated screenshots.
The public Pages URL still returned the old landing/logo and HTTP 404 for
`assets/home.css`. A successful catalog Pages deployment did not copy `site/`
from main; `scripts/publish-site.sh` is the explicit site publication path.

Follow-up changes: one neutral/slate palette for landing and documentation,
matching theme selector, versioned stylesheet/logo URLs, corrected screenshot
navigation anchor, and narrow-screen documentation overflow fixes for grid list
items and tables. Existing legal/privacy wording is preserved.

Browser QA: all four pages at 390/1280px in light/dark (16 combinations), all
images decoded, no page JS errors, mobile menu navigates to guide. Initial QA
found knowledge list/table intrinsic width overflow at 390px; after correction
full matrix PASS. `git diff --check` PASS. This is visual/site QA, not VPN QA.

Publication uses the existing script, which preserves the newest hosting catalog
and serves release listings dynamically from GitHub. No application version bump
or application release is involved.

Published to gh-pages after task authorization. Pages run 49676374853 succeeded.
Public index, CSS, home CSS and SVG match source bytes; public browser matrix
also PASS for all 16 combinations. Before publication home.css returned 404.
