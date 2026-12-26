# Portfolio and funds

This guide covers viewing holdings, net and day positions, auction holdings, and account margins, along with how `kite` computes portfolio totals and handles incomplete records.

```bash
kite portfolio holdings
kite portfolio positions
kite user margins
```

All portfolio and margin inspection commands are read-only and require an active session (see [Getting started](getting-started.md)). For position product conversion (`kite portfolio convert`), a dry-run preview is shown unless `--confirm` is passed. `kite portfolio authorise` starts a CDSL authorisation that you finish in your browser.

## Portfolio summary

`kite portfolio summary` reads holdings, positions, orders and margins at the same time, so the figures can be a moment apart. A failed request stops the summary.

Invested value, current value, unrealised P&L and daily P&L cover equity holdings only. The summary reports excluded rows and ranks up to three gainers and three losers by rupee contribution to daily P&L. Open positions count nonzero net rows. Pending orders use the same filter as `kite orders list --status OPEN`. Available equity margin uses the live balance, falling back to net margin.

## Holdings

```text
$ kite portfolio holdings
INSTRUMENT    QTY     AVG     LTP    CUR VALUE           P&L   NET CHG  DAY CHG
NSE:AARON   1,001  161.00  352.95  3,53,302.95  +1,92,141.95  +119.22%   +0.17%
BSE:SBIN       16  801.78  762.45    12,199.20       -629.30    -4.91%   -0.52%
───────────────────────────────────────────────────────────────────────────────
Total                              3,65,502.15  +1,91,512.65  +110.07%   +0.15%

Invested ₹1,73,989.50 · Current ₹3,65,502.15 · Day's P&L +₹537.40
```

### Column definitions

| Column | Calculation |
| :--- | :--- |
| `QTY` | Total quantity: `free quantity + T1 quantity + collateral (pledged) quantity + MTF quantity` |
| `AVG`, `LTP` | Kite's `average_price` and `last_price` |
| `CUR VALUE` | `LTP × QTY` |
| `P&L` | `(LTP − AVG) × QTY` |
| `NET CHG` | `P&L ÷ (AVG × QTY)`, expressed as a percentage |
| `DAY CHG` | Kite's `day_change_percentage` |

> [!NOTE]
> `QTY` can exceed the raw `quantity` field in Kite's API response. In the example above, `NSE:AARON` has 1 free share in demat and 1,000 shares held under MTF, giving a total `QTY` of `1,001`. `kite` computes `P&L` from the combined quantity.

### MTF holdings

Kite's `average_price` covers all the shares of a holding, including its MTF shares. Pass `--mtf` to see only the MTF shares with their own average price, as Kite web's **MTF** filter shows them:

```text
$ kite portfolio holdings --mtf
INSTRUMENT    QTY     AVG     LTP    CUR VALUE           P&L   NET CHG  DAY CHG
NSE:AARON   1,000  100.00  352.95  3,52,950.00  +2,52,950.00  +252.95%   +0.17%
───────────────────────────────────────────────────────────────────────────────
Total                              3,52,950.00  +2,52,950.00  +252.95%   +0.17%

Invested ₹1,00,000.00 · Current ₹3,52,950.00 · Day's P&L +₹600.00
```

With `--json`, `--mtf` keeps the full record of each holding that has MTF shares.

### Portfolio totals

The `Total` row and summary footer aggregate all holdings that have a valid P&L:

- **Invested** — Sum of `AVG × QTY` across included holdings.
- **Current** — Sum of `LTP × QTY` across included holdings.
- **Day's P&L** — Sum of `(LTP − close_price) × QTY` (falling back to Kite's per-share `day_change` when `close_price` is unavailable).
- **Total `DAY CHG`** — Day's P&L as a percentage of the previous close value.

When you have no holdings, `kite` prints `No holdings.` on `stderr` and nothing on `stdout`.

### Warning: excluded holdings

A holding cannot have its P&L computed when Kite flags it as discrepant, when its `last_price` is zero, or when a required field is missing. In these cases, `kite` displays `–` in the affected columns, excludes the row from portfolio totals, and prints a warning on `stderr`:

```text
$ kite portfolio holdings
INSTRUMENT    QTY     AVG     LTP    CUR VALUE           P&L   NET CHG  DAY CHG
NSE:AARON   1,001  161.00  352.95  3,53,302.95  +1,92,141.95  +119.22%   +0.17%
BSE:SBIN       16  801.78  762.45          –             –        –      -0.52%
───────────────────────────────────────────────────────────────────────────────
Total                              3,53,302.95  +1,92,141.95  +119.22%   +0.17%

Invested ₹1,61,161.00 · Current ₹3,53,302.95 · Day's P&L +₹600.60
warning: excluded 1 incomplete, discrepant or unpriced holdings from totals
```

This matches Kite Web's behaviour. Check the flagged holding in Kite Web or Console if it requires a discrepancy resolution (such as entering an off-market transfer price).

## Positions

```text
$ kite portfolio positions
Net positions
PRODUCT  INSTRUMENT              QTY     AVG        LTP      P&L  DAY P&L
NRML     MCX:LEADMINI17DECFUT      1  161.05     161.05     0.00     0.00
NRML     MCX:GOLDGUINEA17DECFUT    0    0.00  23,355.00  +801.00  +276.00
CO       NSE:SBIN                  0    0.00     308.40    -2.00    -2.00
─────────────────────────────────────────────────────────────────────────
Total                                                    +799.00  +274.00

Day positions
PRODUCT  INSTRUMENT              QTY        AVG        LTP     P&L
NRML     MCX:GOLDGUINEA17DECFUT   -3  23,340.00  23,355.00  -93.00
NRML     MCX:LEADMINI17DECFUT      1     161.05     161.05    0.00
CO       NSE:SBIN                  0       0.00     308.40   -2.00
──────────────────────────────────────────────────────────────────
Total                                                       -95.00
```

- **Net positions** include overnight positions carried forward from previous sessions.
- **Day positions** show activity from today's trading session only.
- `P&L` displays Kite's `pnl` field for each row, and `Total` is the sum of that column.
- `DAY P&L` displays Kite's `m2m` field, today's profit or loss. Quantity carried overnight is measured from the previous close.
- An open position without an average price shows `N/A` for both and is left out of the totals, matching Kite Web.
- A row with `QTY` of `0` represents a closed position (dimmed on colour terminals). A negative `QTY` indicates a short position.

### Group positions

`--group-by underlying` puts all expiries of an underlying together. `--group-by underlying-expiry` keeps each expiry apart:

```text
$ kite portfolio positions --group-by underlying-expiry
Net positions
PRODUCT  INSTRUMENT                  QTY        AVG        LTP        P&L    DAY P&L
         CRUDEOIL - Jul 25 (1)                                  -2,000.00  -2,000.00
NRML     MCX:CRUDEOIL25JULFUT        100   5,650.00   5,630.00  -2,000.00  -2,000.00
         Equity (1)                                               +125.00    +125.00
MIS      NSE:INFY                     10   1,600.00   1,612.50    +125.00    +125.00
         NIFTY 50 - 17 Jul (2)                                  +3,675.00    +900.00
NRML     NFO:NIFTY2571725000CE      -150     120.00      95.50  +3,675.00    +900.00
NRML     NFO:NIFTY2571725000PE       150       0.00      64.25      N/A        N/A
         NIFTY 50 - Jul 25 (1)                                  +6,000.00  +1,500.00
NRML     NFO:NIFTY25JULFUT            75  25,100.00  25,180.00  +6,000.00  +1,500.00
         NIFTY BANK - Jul 25 (1)                                  -420.00    -420.00
NRML     NFO:BANKNIFTY25JUL57000PE     0       0.00     310.00    -420.00    -420.00
         Others (1)                                             +1,500.00    +300.00
NRML     NFO:ACC25JULFUT             300   1,950.00   1,955.00  +1,500.00    +300.00
────────────────────────────────────────────────────────────────────────────────────
Total                                                           +8,880.00    +405.00

Day positions
PRODUCT  INSTRUMENT                 QTY       AVG       LTP        P&L
         CRUDEOIL - Jul 25 (1)                               -2,000.00
NRML     MCX:CRUDEOIL25JULFUT       100  5,650.00  5,630.00  -2,000.00
         Equity (1)                                            +125.00
MIS      NSE:INFY                    10  1,600.00  1,612.50    +125.00
         NIFTY BANK - Jul 25 (1)                               -420.00
NRML     NFO:BANKNIFTY25JUL57000PE    0      0.00    310.00    -420.00
──────────────────────────────────────────────────────────────────────
Total                                                        -2,295.00
```

- Each group shows its position count, with its total P&L and day's P&L.
- Group names are modelled on Kite Web's. Shares are in `Equity`, and index contracts are under the index, such as `NIFTY 50`. `NIFTY 50 - 17 Jul` is a weekly expiry and `NIFTY 50 - Jul` a monthly one. A monthly expiry in another year adds the year, as in `Jul 25`.
- `Others` holds contracts that are not in the current instrument list.
- Grouping uses the [instrument cache](market-data.md) and downloads it when it is out of date. If that fails, the positions print ungrouped with a warning.
- Run `kite portfolio positions --json --group-by underlying-expiry --include-groups` for totals alongside the original arrays. Each entry in `groups.net` or `groups.day` contains a label, zero-based indices into the matching array, `pnl` and `day_pnl` (M2M). A total is null if no row qualifies or a row lacks a value it needs. An unavailable instrument list fails this request.
- `--json` output is the same with or without `--group-by`.

## Convert a position

`kite portfolio convert` converts an open position's product type (for example, between `MIS` and `CNC`). Because it modifies your account state, it runs as a dry run until you add `--confirm`:

```text
$ kite portfolio convert --exchange NSE --tradingsymbol INFY --transaction-type BUY \
    --position-type day --quantity 1 --old-product MIS --new-product CNC
DRY RUN  nothing was sent to Kite

PUT /portfolio/positions
exchange          NSE
tradingsymbol     INFY
transaction_type  BUY
quantity          1
new_product       CNC
old_product       MIS
position_type     day
hint: add --confirm to convert the position
```

See [Orders — Dry run by default](orders.md#dry-run-by-default) for details on write previews.

## Authorise holdings for a sell

Accounts without a DDPI or POA must authorise holdings at CDSL before selling them. `kite portfolio authorise` asks Kite for an authorisation that covers all your demat holdings and prints its link:

```text
$ kite portfolio authorise
https://kite.zerodha.com/connect/portfolio/authorise/holdings/your_api_key/na8QgCeQm05UHG6NL9sAGRzdfSF64UdB
hint: open this link in a browser and enter your CDSL TPIN and OTP there
```

The command authorises nothing itself, so it has no `--confirm`. The TPIN and OTP are entered in your browser, never in `kite`. With `--json`, the output is `{"url": "..."}`. If your account doesn't need this step, the command says so and exits with code `1`.

In the TUI, press `a` on Holdings to do the same and open the link.

## Auction holdings

`kite portfolio auctions` lists holdings eligible for sale in an exchange auction, including the `AUCTION_NUMBER` required when placing an auction order:

```text
$ kite portfolio auctions
AUCTION_NUMBER  EXCHANGE  TRADINGSYMBOL  QUANTITY  AVERAGE_PRICE  LAST_PRICE    PNL
20              NSE       ASHOKLEY              1         131.95      142.50  10.55
34              NSE       BHEL                  5          75.95       81.10  25.75
7529            NSE       SBIN                  3         573.40      593.75  61.05
```

## Funds and margins

```text
$ kite user margins
                       EQUITY    COMMODITY
Available margin    99,725.05  1,00,661.70
Used margin       1,45,706.55         0.00
Opening balance   2,45,431.60  1,00,661.70
Cash              2,45,431.60  1,00,661.70
Collateral               0.00         0.00
Payin                    0.00         0.00
SPAN              1,01,989.00         0.00
Exposure            38,981.25         0.00
Options premium          0.00         0.00
Delivery                 0.00         0.00
M2M realised           761.70         0.00
M2M unrealised           0.00         0.00
```

- **Available margin** — Kite's `net` figure (funds available for new trades).
- **Used margin** — Kite's `utilised.debits`.
- **Breakdown rows** — Populated from Kite's `available` and `utilised` margin objects.
- Pass `--segment equity` or `--segment commodity` to view a single segment.

To calculate required margins and statutory charges before placing an order or basket, see [Orders — Margins and charges](orders.md#margins-and-charges).

## Mutual fund holdings

Mutual fund holdings are queried via `kite mf holdings`. See [Mutual funds](mutual-funds.md).

---

[Back to the user guide](README.md)
