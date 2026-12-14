Made-up OMSGuru pages in the shape of the real ones (the selectors `ultron/portals/omsguru.py` reads), with no real
order, customer or account in them: this repo is public. `rust/tools/golden.py` runs the Python parsers over each
page and writes their answers to `../golden/`; the Rust tests (`crates/ultron-portals/tests/omsguru_parity.rs`)
must give the same answers.
