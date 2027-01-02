# Price alerts

This guide covers viewing and managing account price alerts from the CLI. You can create, modify, enable, disable, and delete both simple and alert-to-order (ATO) alerts. To build an ATO order basket interactively, use the [Terminal UI (TUI)](tui.md#alert-to-order-ato).

## Read alerts

```bash
kite alerts list
kite alerts list --status enabled
kite alerts get <UUID>
kite alerts history <UUID>
kite --json alerts list
```

Replace `<UUID>` with the alert identifier returned by Kite. All alert read commands require an active session.

## Create a simple alert

Alert write commands run as dry-run previews by default:

```bash
kite alerts create --name 'INFY price' --lhs NSE:INFY --operator '>=' --value 1600
```

Pass `--confirm` to create the alert on your Kite account:

```bash
kite alerts create --name 'INFY price' --lhs NSE:INFY --operator '>=' --value 1600 --confirm
```

- **Left-hand attribute (`--attribute`)** — Defaults to `LastTradedPrice`. Pass `--attribute <NAME>` to compare a different field (run `kite alerts create --help` for accepted attribute names).
- **Shell quoting** — Always quote `--operator` (for example, `'>='` or `'>'`) so your shell does not interpret `<` or `>` as file redirection.
- **Comparing two instruments (`--rhs`)** — To compare one instrument field against another instead of a constant `--value`, pass `--rhs` and `--rhs-attribute`:
  ```bash
  kite alerts create --name 'INFY exchanges' \
      --lhs NSE:INFY --attribute ClosePrice \
      --operator '>' \
      --rhs BSE:INFY --rhs-attribute ClosePrice
  ```
- **Instrument resolution** — Symbols are resolved through the local instrument cache. Index instruments are automatically mapped to Kite's `INDICES` exchange.

## Create an alert that places orders (ATO)

An alert-to-order (ATO) alert places up to 20 orders when its condition is met. Kite's servers place them, so `kite` does not have to be running. Pass each order as a JSON object with `--order`:

```bash
kite alerts create --name 'Buy the dip' --lhs NSE:INFY --operator '<=' --value 1400 \
    --order '{"exchange":"NSE","tradingsymbol":"INFY","transaction_type":"BUY","quantity":1,"product":"CNC","order_type":"LIMIT","price":1395}'
```

Repeat `--order` for more orders, or put a JSON array of them in a file and pass `--orders-file orders.json`. Kite places them in the order you give.

| Field | Value |
| --- | --- |
| `exchange`, `tradingsymbol` | The instrument, on `NSE`, `BSE`, `NFO`, or `BFO` |
| `transaction_type` | `BUY` or `SELL` |
| `quantity` | A multiple of the lot size, up to the freeze quantity |
| `product` | `CNC` or `MIS` on `NSE` and `BSE`; `NRML` or `MIS` on `NFO` and `BFO` |
| `order_type` | `MARKET`, `LIMIT`, or `SL`. Kite places a `MARKET` order as a price-protected `LIMIT` order |
| `price` | For `LIMIT` and `SL` |
| `trigger_price` | For `SL` |
| `validity` | `DAY` (default), `IOC`, or `TTL` (not on `BFO`) |
| `validity_ttl` | For `TTL`: 1 to 180 minutes |

- The dry run shows the condition and every order (`arms` with `--json`). Review them before you pass `--confirm`: the alert can place them from then on.
- An order that breaks one of these rules, or has any other field, is refused before anything is sent.
- With `--confirm`, `kite` reads the current price first. It refuses a condition that is already true, because the orders would go out at once, and one it cannot check, such as `VolumeTraded` of an index or `DayChange` of a share that has no previous close.
- The condition needs a constant `--value`, and it cannot be on `MCX`, `NCO`, `CDS`, `BCD`, or a global index such as `GIFT NIFTY`.

## Modify an alert

```bash
kite alerts modify <UUID> --value 1650
kite alerts modify <UUID> --name 'New name' --confirm
kite alerts modify <UUID> --rhs BSE:INFY
```

- `kite alerts modify` fetches the existing alert from Kite first (including during a dry run, which therefore requires a session) so that omitted fields and the alert's current status are preserved.
- Changing `--rhs` preserves the stored right-hand attribute unless you also pass `--rhs-attribute`.
- You must specify at least one field to update.
- An ATO alert keeps its orders unless you pass `--order` or `--orders-file`, which replace all of them. The dry run lists the new orders and the ones it takes out (`removes` with `--json`). For a disabled alert, `--json` names the orders `saves` instead of `arms`: they are saved, but cannot be placed until you enable it.
- Orders passed for a simple alert turn it into an ATO alert. If it is enabled, it can place them as soon as you confirm.
- To change or reorder single orders, or to turn an ATO alert back into a simple one, use the [TUI alert editor](tui.md#alert-to-order-ato).

## Enable, disable, or delete

```bash
kite alerts enable <UUID>
kite alerts disable <UUID> --confirm
kite alerts delete <UUID1> <UUID2> --confirm
```

- All three commands run as dry runs unless `--confirm` is passed (`--dry-run` always takes precedence over `--confirm`).
- `enable` and `disable` fetch the stored alert first (requiring a session even for dry runs) and preserve its condition, alert type, and order basket.

> [!WARNING]
> Enabling an **alert-to-order (ATO)** alert arms its order basket on Kite's servers; when the condition triggers, Kite will submit those orders. The dry run of `enable` shows the condition and every order in the basket (`arms` with `--json`). Always review them before passing `--confirm`. If Kite leaves out the basket, or details of an order in it, `enable` refuses. With `--confirm` it also refuses a condition that is already true or cannot be checked, as `create` does.

See [Orders — Dry run by default](orders.md#dry-run-by-default) for write safety rules and [Scripting](scripting.md) for exit codes and `--json` output.

---

[Back to the user guide](README.md)
