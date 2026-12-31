<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/auden-wordmark.svg">
  <img src="assets/brand/auden-wordmark-light.svg" alt="Auden" width="280">
</picture>

### Auden · אודן

**Desktop bookkeeping for Israeli businesses, written in Rust.**<br>
A local, offline accounting program: double-entry books for companies, a single-entry cash
book for a sole trader, tax documents printed in Hebrew, and the reports an Israeli
bookkeeper runs every month. Every business keeps its own SQLite file; nothing leaves the
machine.

<br>

<a href="#-quick-start"><img src="https://img.shields.io/badge/🚀_Quick_Start-06B6D4?style=for-the-badge&logoColor=white" alt="Quick Start"></a>
<a href="#-features"><img src="https://img.shields.io/badge/✨_Features-D98324?style=for-the-badge&logoColor=white" alt="Features"></a>
<a href="#-architecture"><img src="https://img.shields.io/badge/🧠_Architecture-0D1117?style=for-the-badge&logoColor=white" alt="Architecture"></a>
<a href="#-desktop-app"><img src="https://img.shields.io/badge/🎮_Desktop_App-4B5563?style=for-the-badge&logoColor=white" alt="Desktop App"></a>

<br><br>

![Rust](https://img.shields.io/badge/Rust-2024_edition-000000?style=flat-square&logo=rust&logoColor=white)
![SQLite](https://img.shields.io/badge/SQLite-bundled-003B57?style=flat-square&logo=sqlite&logoColor=white)
![Window](https://img.shields.io/badge/Window-GPUI-4B5563?style=flat-square)
![UI](https://img.shields.io/badge/UI-Hebrew_RTL-2E7D32?style=flat-square)
[<img src="https://img.shields.io/badge/📖_README-in_Hebrew-4B5563?style=flat-square" alt="README in Hebrew">](README-he.md)

</div>

---

## 📑 Table of Contents

<table>
<tr>
<td valign="top" width="33%">

**Getting Started**
- [✨ Features](#-features)
- [🧠 Architecture](#-architecture)
- [🚀 Quick Start](#-quick-start)

</td>
<td valign="top" width="33%">

**Daily Use**
- [🎮 Desktop App](#-desktop-app)
- [💻 Command Line Workflow](#-command-line-workflow)
- [🧱 Project Structure](#-project-structure)

</td>
<td valign="top" width="33%">

**Reference**
- [✅ Roadmap & Checklist](#-roadmap--checklist)
- [🔧 Configuration Matrix](#-configuration-matrix)
- [💡 Design Decisions](#-design-decisions--reliability)
- [🚧 Known Limitations](#-known-limitations)
- [📜 Rights & Credits](#-rights--credits)

</td>
</tr>
</table>

---

## ✨ Features

<table>
<tr>
<td width="33%" valign="top">

### 🏢 Business registry
The `auden.db` registry lists businesses: name, number, type, VAT status. Each business opens its own book at `books/<number>.auden.db` with an independent migration chain.

</td>
<td width="33%" valign="top">

### 📚 Double-entry ledger
A chart of accounts with type, side and report section, journal entries with balanced lines, opening balances per year, and a year close that carries balances forward.

</td>
<td width="33%" valign="top">

### 🧾 Seven document types
Tax invoice, tax invoice/receipt, proforma, delivery note, return note, quote and order, with per-type settings in `doctype`. A quote or order converts to an invoice; a return note names its delivery note; cancelling keeps the document and its number.

</td>
</tr>
<tr>
<td width="33%" valign="top">

### 💳 Receipts and deposits
A receipt takes cash, transfer, card or cheque payments, closes open documents and posts to the journal once `doc settings` names the receivable account. Deposits and their cancellations keep their lines, and `doc from-payment` invoices a deferred payment.

</td>
<td width="33%" valign="top">

### 📊 Financial reports
Ledger, trial balance, profit and loss, balance sheet, customer and supplier balances, aging, debt aging, open and due documents, sales by month, customer or item.

</td>
<td width="33%" valign="top">

### 🧮 VAT reports
Output and input VAT for a month or a year, a comparative report against the previous month or last year, and cumulative VAT balances from the start of the year.

</td>
</tr>
<tr>
<td width="33%" valign="top">

### 💵 Cash side
A single-entry cash book for a sole trader (exempt or registered) with monthly and yearly summaries, item cards and groups with prices and cost, and a cheque due-date tool with an audit table.

</td>
<td width="33%" valign="top">

### 🏦 Banks and reconciliation
Bank accounts, statement pages entered row by row or imported from Excel or CSV files, matching a book movement to a statement row, unmatching, and a reconciliation report with the gap.

</td>
<td width="33%" valign="top">

### 🛒 Suppliers and imports
Supplier expense invoices with input VAT, open supplier balances, a self invoice (חשבונית עצמית) for a foreign supplier and an import declaration (רשימון יבוא).

</td>
</tr>
<tr>
<td width="33%" valign="top">

### 🔁 Retainers and projects
A fixed monthly retainer per customer, generated for a whole month in one run, and projects attached to documents with a per-project profit report.

</td>
<td width="33%" valign="top">

### 👥 Users, roles and audit
PBKDF2-HMAC-SHA256 passwords at 600,000 rounds, roles with five named permissions, deactivated users, and a security audit table.

</td>
<td width="33%" valign="top">

### 🖨 Print, PDF and CSV
Documents print from the window as A4 PDF (krilla, embedded Assistant font, rustybuzz shaping, visual-order runs) with an HTML copy. The CLI exports five reports and the customer list to CSV; the window exports four reports and three sales views.

</td>
</tr>
</table>

---

## 🧠 Architecture

Four workspace crates. `crates/core` is pure domain logic with no IO, `crates/store` owns SQLite (schema, migrations, repositories, print and PDF rendering), `crates/cli` is the `auden` binary that parses flags and drives the other two, and `crates/ui` is the GPUI desktop window, kept out of the default workspace members so `cargo test` stays light.

One request, from the command line to the book:

```
auden --book 513456780 doc add --type invoice --date 2026-12-29 --customer 1 \
      --line "Consulting|2|1500"

crates/cli     parse flags, open the registry, resolve books/513456780.auden.db
     |
     v
crates/store   open the book: foreign_keys on, WAL required, book migrations to version 28
     |
     v
crates/core    validate the kind and lines, VAT on the subtotal rounded half up, i64 agorot
     |
     v
crates/store   one immediate transaction: next number from document_counter,
               document and document_line rows, journal entry to the receivable,
               VAT and income accounts
```

---

## 🚀 Quick Start

```bash
git clone https://github.com/Omer-Dahan/auden.git
cd auden
cargo test
cargo build --release -p auden-cli
export PATH="$PWD/target/release:$PATH"
auden --help
```

A first book, from an empty directory. The commands below were run against the tree this README describes:

```bash
# a registry and the first business
auden business add --name "Alon Carpentry" --number 513456780 --type company

# sort codes classify accounts for the VAT report
auden --book 513456780 account sort-code --code 100 --name "Sales 18%" --class taxable_sales --rate 18
auden --book 513456780 account sort-code --code 200 --name "Customers" --class outside
auden --book 513456780 account sort-code --code 300 --name "Cash" --class outside
auden --book 513456780 account sort-code --code 400 --name "VAT output" --class outside

# four accounts, then tell documents where to post
auden --book 513456780 account add --code 1000 --name "Customers" --type asset --sort-code 200
auden --book 513456780 account add --code 1100 --name "Cash" --type asset --sort-code 300
auden --book 513456780 account add --code 2000 --name "VAT output" --type liability --sort-code 400
auden --book 513456780 account add --code 4000 --name "Income" --type income --sort-code 100
auden --book 513456780 doc settings --vat-rate 18 \
      --receivable 1000 --vat-account 2000 --income 4000 --cash 1100

# a customer, an invoice, and a receipt that closes it
auden --book 513456780 customer add --name "Dana Levi" --type customer
auden --book 513456780 doc add --type invoice --date 2026-12-29 --customer 1 \
      --line "Consulting|2|1500"
auden --book 513456780 receipt add --date 2026-12-29 --customer 1 \
      --pay "cash|3540" --close "invoice|1|3540"

# the trial balance with opening balances
auden --book 513456780 report trial-balance --from 2026-01-01 --to 2026-12-31 --opening
```

- These commands write `auden.db` and `books/513456780.auden.db` in the working directory.
- The VAT report classifies every account posted to in the period by its sorting code, so a book needs the codes
  above before `report vat` can run.
- As of this writing, `cargo test` reports 180 passing tests.

---

## 🔌 MCP Server

`auden-mcp` speaks the Model Context Protocol over stdio (newline-delimited JSON-RPC 2.0) and exposes every runnable
CLI command as a tool: `business_add`, `customer_list`, `doc_add`, `report_vat`, `settings_code_list` and so on. Tool
schemas are generated from the CLI's own argument definitions, and a call returns the same Hebrew text the CLI prints.
A failed command returns `isError: true`.

```bash
cargo build --release -p auden-mcp
./target/release/auden-mcp --db /path/to/auden.db
```

Client configuration:

```json
{
  "mcpServers": {
    "auden": {
      "command": "/path/to/auden/target/release/auden-mcp",
      "args": ["--db", "/path/to/auden.db"]
    }
  }
}
```

- The database is fixed when the server starts: `--db PATH`, else `AUDEN_DB`, else `auden.db` in
  `AUDEN_DATA_DIR` or in the server's working directory. No tool takes a `db` argument, and a call that sends one fails.
- `book` is the business number. Unlike the CLI, the server fills it in when the registry holds exactly one business.
- The server does not need the `auden` binary: it links the CLI and runs each call in a child copy of itself.
- Tools include commands that change and delete data, so let the client ask before running them.

---

## 🎮 Desktop App

```
cargo build -p auden-ui
```

Building the window needs the GPUI system libraries; `docs/gpui-feasibility.md` records how the header-only development packages were unpacked into a user sysroot on a machine without root access.

<table>
<tr>
<td width="50%" align="center">

**Launcher**

![Launcher](docs/screenshots/launcher.png)

</td>
<td width="50%" align="center">

**Business dashboard**

![Dashboard](docs/screenshots/dashboard.png)

</td>
</tr>
</table>

Both screenshots come from the demo data of `crates/ui/tools/screenshot.sh`.

- The window opens on a launcher of all businesses: cards with the open balance and open documents count, search, "עוסק חדש", and a "…" menu per card for edit and delete.
- Entering a business opens its workspace on the dashboard: open balance, overdue, income this month, VAT to pay, and quick actions for a new invoice or receipt.
- One horizontal category bar runs across the top, in the traditional menu order. A category drops down its commands; built pages open, unbuilt ones stay dimmed "בקרוב".
- Screens so far: launcher, dashboard, customers, documents and the new-invoice form, receipts, expenses, sales reports, reports, the ledger, the deposit book, bank and settings.
- The ledger (כרטסת) shows one account or a range of accounts for a period, opens the journal entry behind a line, exports to CSV and prints.
- The deposit book (הפקדות) records deposits of the cheques and cash that wait, cancels and re-creates them, and lists the cheques with the overdue ones first; a due date is corrected from the keyboard, with a warning when the cheque was already deposited.
- The bank page shows a statement beside the ledger balance: statement files are read from the window, proposed matches are approved with Enter, a row is matched by hand or gets a journal entry of its own, a match is undone with a reason, and the reconciliation report exports to CSV. A bank account is still defined with `auden bank add`.
- Everything is Hebrew and right-to-left; `AUDEN_THEME=dark` switches the palette and `AUDEN_DIR=ltr` flips the direction for layout tests.
- Printing a document to HTML and PDF lives only in the window; the CLI has no print command. The window also exports four reports and three sales views as CSV.
- `crates/ui/tools/screenshot.sh` (it needs `xvfb-run` and `ffmpeg`) renders any page on a virtual X server to a PNG, with sample data when `AUDEN_DEMO=1`:

```bash
AUDEN_DEMO=1 sh crates/ui/tools/screenshot.sh target/launcher.png light launcher
```

---

## 💻 Command Line Workflow

The `auden` binary covers accounting, reports and exports. `auden --help` lists the 26 command groups; the usual path through a month:

- `auden business add` registers a business, then `auden book init` or the first `--book` command creates its file.
- `auden doc add` issues a document. `doc convert` turns a quote or order into an invoice, `doc open` shows a customer's open documents and unused credit, `doc close-manual` and `doc reopen` move a closing by hand, and `doc credit` issues a credit note for an amount in agorot.
- `auden receipt add --pay ... --close ...` records money and closes the documents it pays.
- `auden expense add` books a supplier invoice with input VAT; `self-invoice add` and `import-decl add` cover foreign suppliers and customs declarations.
- `auden bank add` defines a bank account and its ledger account; `auden bank import <bank|branch|number> --file <file> [--preview]` reads a statement file (xls, xlsx or delimited text), `bank undo <intake>` removes what it added, `bank match` links a row to a book movement, and `report bank-recon` shows what is still unmatched.
- `auden item add`, `item group` and `item show` keep item cards, groups, prices and cost.
- `auden retainer run --year 2026 --month 12` generates that month's recurring invoices.
- `auden report vat --year 2026 --month 12` prints the VAT report; `export pnl --from 2026-01-01 --to 2026-12-31 --csv <file>` writes a report as CSV.
- `auden backup create --to <dir>` writes one business to one file with `VACUUM INTO`; `backup restore` adds it to a registry, and `backup list` and `backup verify` check what is there. Older folder backups are still read.
- `auden --book <number> backup create --to <dir> --protected` makes a file to send, for example to an accountant: an AES-256 zip that 7-Zip and WinRAR open with the password. The password is read from the input, twice, and needs at least 8 characters. The business name is only inside the encrypted content; the file name has the date and the business number. `backup verify` and `backup restore` ask for the password.
- `auden --book <number> maintenance foreign-export --to <dir>` writes accounts, cards, items and journal entries for other software. In the desktop app the same export is under the maintenance menu.

CLI help, prompts and error messages are Hebrew, like the window. The document type flag accepts the Hebrew names and the ASCII aliases (`invoice`, `invoice-receipt`, `proforma`, `delivery`, `return`, `quote`, `order`).

---

## ✅ Roadmap & Checklist

The product is built around one book per business. This is where it stands and what is still open; everything under Done has CLI commands and tests in this repository, and everything under Not built yet is still waiting for someone to pick it up.

<table>
<tr>
<td valign="top" width="50%">

### Done

- Business registry, a book file per business, migration chains
- Chart of accounts, journal entries, opening balances, year close
- Seven document types, conversion, open-document closing, cancellation
- Credit notes, receipts, deposits, document type settings
- Customer and supplier cards, contact details, payment terms
- Item cards, groups, prices and cost
- Financial reports: ledger, trial balance, profit and loss, balance sheet, aging, balances, open and due documents, sales
- VAT reports: month or year, comparative, cumulative balances
- Withholding tax on customer receipts and supplier payments at the card rate, with a report for each side
- Single-entry cash book, cash register, cheque due-date correction
- Bank accounts, statement pages, Excel and CSV import, reconciliation
- Supplier expense invoices, self invoice, import declaration
- Retainers and projects with a per-project report
- Users, roles and audit tables
- Backup and restore with VACUUM INTO, CSV export
- Desktop UI: launcher, dashboard, customers, documents and the new-invoice form, receipts, expenses, sales reports, reports, the ledger, the deposit book and cheques, settings, bank statements and reconciliation
- PDF and HTML document printing from the desktop app

</td>
<td valign="top" width="50%">

### Not built yet

- Israel invoice allocation numbers (הזדהות and reset)
- Exchange rates: intake and update
- Initialization lists and company data: companies, periods, currencies, countries
- Maintenance: import and export with other programs, moving data between computers, year transfer, card import from text files
- Desktop UI for the remaining command groups: cash register, retainers, projects, items, users and roles, backup, export, document administration
- Windows build, rendering and input verification
- Login and permission enforcement; audit rows for opening-balance edits and for settings changes made in the window

</td>
</tr>
</table>

**Picking something up.** Each area is one module in `crates/core` (domain logic), a repository in `crates/store` (SQLite, documents, printing), one file per command group in `crates/cli`, and a screen in `crates/ui`. `cargo test` runs the default crates; the desktop crate is built separately with `-p auden-ui`. Open an issue for the item you want or for a mismatch you found, add tests beside the code you change, and keep the interface Hebrew and right-to-left.

---

## 🧱 Project Structure

```
crates/
  core/      domain logic, no IO: accounts, journal, documents, receipts, VAT, aging, print pages
  store/     SQLite: registry, book, migrations (registry 2, book 28), repositories,
             HTML and PDF rendering, backup, CSV export
  cli/       the auden binary: command modules for 26 command groups
  mcp/       the auden-mcp binary: the CLI as MCP tools over stdio
  ui/        GPUI desktop window, outside the default members: launcher, dashboard,
             screens, demo data, tools/screenshot.sh
assets/
  brand/     wordmark light and dark, mark, PNG and ICO icons
  fonts/     Assistant Regular and Bold, with OFL.txt
docs/        gpui-feasibility.md: building and rendering GPUI on a virtual display
tools/       brand_check.py, brand_render.py, brand_trace.py: artwork checks and export
```

---

## 🔧 Configuration Matrix

| Variable | Group | What it does | Default |
|---|---|---|---|
| `AUDEN_DATA_DIR` | Data | Shared folder holding `auden.db` and `books/`, for the desktop app, the CLI and the MCP server; the app also takes `--data-dir` | unset |
| `AUDEN_DB` | Data | Registry file the desktop app opens; `--db` overrides it | `auden.db` |
| `AUDEN_BOOK` | Data | Business number used when `AUDEN_PAGE` names a workspace page; `--book` overrides it | none (launcher) |
| `AUDEN_DEMO` | Demo | `1` replaces the data files with generated sample data in a temp directory | unset |
| `AUDEN_THEME` | Appearance | `dark` for the dark palette, anything else light | `light` |
| `AUDEN_DIR` | Appearance | `ltr` for a left-to-right layout test, anything else right-to-left | right-to-left |
| `AUDEN_PAGE` | Automation | Workspace page to enter directly (`launcher`, `home`, `customers`, and so on) | launcher |
| `AUDEN_SIZE` | Automation | Window size as `<width>x<height>`; the window minimum is 900x600 | `1024x700` |
| `AUDEN_DIALOG` | Automation | Opens a dialog or runs a scripted state on the page: `add`, `invalid`, `detail`, `new`, `new-filled`, `new-issued`, `new-saved`, `menu`, `edit`, `delete`, report and view names, `changed`, `saved`, `month` | unset |
| `AUDEN_EXPORT_DIR` | Exports | Folder the UI writes CSV files to | `exports/` beside the registry |
| `GPUI_SYSROOT` | Build | Unpacked dev-package sysroot used by `screenshot.sh` | `~/.cache/gpui-sysroot` |

The CLI has two global data flags: `--db <file>` (default `auden.db`, inside `AUDEN_DATA_DIR` when it is set) and `--book <number>`.

### Several users on one server

On a Windows server where each user works in their own RDP session, set the system environment variable
`AUDEN_DATA_DIR` to one folder such as `C:\ProgramData\Auden`, and grant Modify on that folder to the `Users`
group (from an elevated prompt):

```bat
mkdir C:\ProgramData\Auden
icacls C:\ProgramData\Auden /grant *S-1-5-32-545:(OI)(CI)M
setx /M AUDEN_DATA_DIR C:\ProgramData\Auden
```

Users see the variable after they sign in again. Every process with the same `AUDEN_DATA_DIR` sees the same
businesses. When Auden creates the folder itself it grants the same right; on Unix it creates folders 2770 and
files 0660, so the users need a common group that owns the folder. An explicit `--db` or `AUDEN_DB` still wins.
When `AUDEN_DATA_DIR` is unset, the per-user default stays as it was.

---

## 💡 Design Decisions / Reliability

- **Money is never a float.** Every amount is an `i64` count of agorot, parsed from decimal shekel text and formatted back to shekels. Line totals, VAT on the document subtotal and allocations stay in integer arithmetic.
- **One SQLite file per business, WAL enforced.** The registry and each book have separate migration chains; opening a file runs the chain inside an immediate transaction, refuses a file newer than the binary, and fails if WAL cannot be enabled. Foreign keys are on.
- **A document number is never reused.** `doc cancel` keeps the document and its number in the book, writes who cancelled it and why into `audit_log` and, when the document was posted, posts a reversing journal entry. A partial or full credit note is a separate command, `doc credit`.
- **These corrections are audited.** Cash register edits, cheque due-date changes, bank match and unmatch, document cancellations and manual document closing and reopening each write an audit row. Opening-balance edits and settings changes made in the window are not audited.
- **Backups are consistent.** `backup create` uses `VACUUM INTO`, which reads one snapshot including what is still only in the WAL; restore never writes over an existing book and never touches the source.
- **Passwords are stored with a scheme prefix.** PBKDF2-HMAC-SHA256 at 600,000 rounds (the OWASP minimum for this construction), a per-password random salt, stored as `pbkdf2-sha256$rounds$salt$hash`, compared over every byte so timing does not leak.
- **Hebrew print is laid out here.** The PDF writer wraps lines, splits each line into runs in visual order with `unicode-bidi`, shapes with `rustybuzz` and embeds the Assistant font, so the PDF does not depend on fonts installed on the reader's machine.
- **Earlier data files are opened where they are.** Files written under the product's previous name are detected next to the requested path and opened in place, never renamed or copied.
- **No server and no sync.** Every feature reads and writes local files; there is no server component.

---

## 🚧 Known Limitations

- **The desktop UI covers part of the product.** The launcher and the workspace pages include expense invoices, the bank page and CSV export of reports. Every other command group (retainers, projects, users and roles, backup, export to a file, document administration) is reachable from the CLI only.
- **The UI ran on Linux/X11 only so far.** It was built and rendered on a virtual X server; Windows build, rendering and input are not verified yet, as noted in `docs/gpui-feasibility.md`. The window ships a Windows resource file (`auden.rc`).
- **The interface and CLI messages are Hebrew.** There is no English interface and no translation switch.
- **Single user at a time.** The files are plain SQLite with WAL; there is no server and no locking across machines.
- **Single-owner model.** There is no login: the books belong to one owner, and every audit row records the operating system user (`USER` or `USERNAME`) and the channel the action came through (`ui`, `cli` or `mcp`). A `--user` value is kept as an extra label and never replaces the OS user. The user and role tables are a future feature and are not enforced.
- **VAT reports read the journal only.** Rows entered in the single-entry cash book appear in `cash summary` and not in `report vat`.
- **No open-source terms have been granted yet.** All rights are reserved by the author; see Rights & Credits below.

---

## 📜 Rights & Credits

The source, the name Auden / אודן and the artwork in `assets/brand` belong to the author. No open-source terms have been granted to this repository yet; all rights are reserved.

The interface font is Assistant (Regular and Bold), from The Amirim Project Authors. Its OFL text, version 1.1, is in `assets/fonts/OFL.txt`.
