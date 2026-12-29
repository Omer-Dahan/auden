<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/auden-wordmark.svg">
  <img src="assets/brand/auden-wordmark-light.svg" alt="Auden" width="240">
</picture>

# Auden (אודן)

Desktop bookkeeping for Israeli businesses, written in Rust. The user interface is Hebrew.

Status: early. The list of businesses (`auden business`), customer and supplier cards, the chart of
accounts (`auden account`), journal entries (`auden journal`), the ledger and trial balance
reports with profit and loss, balance sheet, customer balance, aging and periodic VAT (`auden report`), the single-entry cash book (`auden cash`), sales documents (`auden doc`, per-type settings in `auden doctype`)
and receipts with document closing (`auden receipt`) are available, as are the book settings for VAT
rate, fiscal year and print header (`auden settings`). Receipts do not post to the
journal yet. Before the first tax invoice, set the accounts it posts to with
`auden doc settings`.

Opening balances are typed per account and fiscal year (`auden opening set`) or carried from a
closed year (`auden opening close`). The ledger includes them, and the trial balance does with
`--opening`. The other reports do not use them yet.

## Layout

- `crates/core`: domain logic, no IO.
- `crates/store`: SQLite schema, migrations and repositories. A database file holds one or more businesses.
- `crates/cli`: the `auden` binary.
- `crates/ui`: GPUI window, only a smoke test so far. Not built by default, see
  [docs/gpui-feasibility.md](docs/gpui-feasibility.md).

## Development

```sh
cargo test
cargo run -p auden-cli -- --help
```
