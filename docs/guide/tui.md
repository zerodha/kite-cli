# TUI

This page covers `kite tui`, the full-screen terminal trading interface: navigation, workspaces and panes, watchlists, order and GTT tickets, price alerts, charts, notes, the command palette, keyboard shortcuts, and `tui.json` settings.

```bash
kite                      # Opens the TUI (shows the sign-in screen first if needed)
kite tui                  # Same as above
kite tui --token 408065   # Opens with a temporary watchlist of instrument tokens
```

> [!IMPORTANT]
> The TUI operates on your live Kite account. Orders, GTT triggers, and position conversions always go through a review step that displays the exact request before anything is sent. Certain non-order actions—such as watchlist edits and toggling a simple alert—are sent immediately when you press the key. See [Safety](#safety) for the complete breakdown.

## Contents

- [Start, sign in and quit](#start-sign-in-and-quit)
- [The screen](#the-screen)
- [Getting around](#getting-around)
- [Workspaces and panes](#workspaces-and-panes)
- [Watchlists](#watchlists)
- [Instrument search](#instrument-search)
- [Order ticket](#order-ticket)
- [GTT ticket](#gtt-ticket)
- [Price alerts](#price-alerts)
- [Chart](#chart)
- [Notes](#notes)
- [Command palette and action menu](#command-palette-and-action-menu)
- [Keys reference](#keys-reference)
- [Settings: tui.json](#settings-tuijson)
- [Safety](#safety)
- [Files the TUI writes](#files-the-tui-writes)
- [Connection diagnostics](#connection-diagnostics)
- [What the TUI does not do](#what-the-tui-does-not-do)

---

## Start, sign in and quit

- **Launch:** Running `kite` with no arguments in an interactive terminal opens the TUI. Under `--json` or without a TTY, it prints a usage hint and exits with code `2`.
- **Sign in:** When no saved session exists, the TUI opens the sign-in screen first and prompts for your user ID, password, and two-factor authentication code. `←`/`→`, `Home`/`End`, `Backspace` and `Delete` edit each field. When Kite offers multiple 2FA methods (such as Mobile App Code and SMS / email OTP), press `Tab` to switch methods. For Mobile App Code, open the Kite mobile app on your phone to get the code. For SMS / email OTP, the TUI asks Kite to send the OTP.
- **Session expiry:** When your access token expires, the TUI ends the active session and returns to the sign-in screen with your user ID pre-filled. Press `Ctrl-U` on that screen to sign in as a different user. After signing in, the TUI starts a fresh session; it does not renew tokens automatically in the background.
- **Temporary token mode:** `kite tui --token 408065` (repeat `--token` for multiple instruments) displays those instruments in a temporary, in-memory watchlist. A `--token` session does not read or modify your account's watchlists and does not write to `notes.json`. Theme selections and pane divider positions are still saved to `tui.json`.
- **Quit:** Press `q` or `Ctrl-C` to exit. Inside the notes editor and search or filter inputs, `q` types the letter `q`; `Ctrl-C` quits from anywhere.
- **Changes in flight:** If Kite has not answered an order or another change yet, `kite` closes the full-screen view, waits for the answer and prints it. The rest of a batch, such as several cancels, is still sent. Press `Ctrl-C` to stop waiting; the outcome is then unknown, so check your account.

Bracketed paste inserts text into the focused field. Single-line fields accept only the first line and never treat a pasted newline as confirmation. A pasted number replaces what is in a number field, and goes in whole or not at all: `1,00,000` and `₹1,234.50` work, but `10.00` in `Quantity` leaves the field as it was and shows a message. Pasting on a review screen is ignored. AltGr characters are accepted as text, and `Ctrl-H` acts as `Backspace`.

---

## The screen

```text
 kite  1 Overview  2 Trading  3 Portfolio  4 Option Chain  5 Orders  6 IPO & Bids   ● live | open | 14:32:05 │ tabs + status
┌ > Watchlist · Default ──────┐┌ Chart | NSE:INFY | 5m ──────────────────────┐
│  SYMBOL       LTP     CHG%  ││                                             │
│ ▶NSE:INFY 🔔 1523.40  +0.80  ││   candles of the selected watch row          │ Trading: the
│  NSE:RELIANCE 2891.15 -0.42  ││                                             │ watch list on
│  NSE:NIFTY 50 24312.4 +0.11  │└─────────────────────────────────────────────┘ the left, and
│  ...                         │┌ Depth | INFY ─────┐┌ Open orders (2) ────────┐ what it selects
│                              ││ 5-level ladder     ││ open and pending orders │ on the right
└──────────────────────────────┘└────────────────────┘└─────────────────────────┘
 ⚠ order rejected: Insufficient funds …                                          toasts/messages
 Ctrl-K:commands  Tab:pane  ?:help │ b:buy  s:sell  g:gtt  a:alert │ /:add        key hints
```

- **Header:** Displays one tab per workspace followed by a status strip:
  - **WebSocket state:** `● live`, `◌ connecting`, `◌ reconnecting`, `○ offline`, or `○ auth expired`.
  - **Session indicators:** Session uptime, IST clock, market phase (`pre-open`, `open`, `F&O open` from 15:30 to 15:45, when NSE and BSE have closed but NFO and BFO still trade, or `closed`, also on NSE and BSE trading holidays), and available equity margin.
  - **Update notice:** `update vX.Y.Z` when a newer `kite` release exists (see [Update notice](#update-notice)).
  - **Responsive truncation:** When the terminal width is narrow, the status strip drops the clock and market phase first, then available funds, and then uptime. Workspace tabs drop their number keys first, then the `kite` mark, without truncating workspace names—all tabs fit at 80 columns. Below 80 columns, the header keeps the active tab and as many adjacent tabs as fit, displaying `‹` or `›` on sides with hidden tabs.
- **Main area:** Displays the panes of the active workspace.
- **Message and key-hint bar:** Shows transient status messages (order acknowledgements, errors) colour-coded by severity. When no message is active, it displays contextual key hints grouped by function and separated by a dim `│`:
  1. **Entry points:** `Ctrl-K:commands  ?:help` on a pane, or `Enter`/`Esc` inside a modal.
  2. **Order & alert actions:** `b:buy  s:sell  g:gtt  a:alert`.
  3. **Row actions:** `x:cancel`, `m:modify`, `a:authorise`.
  4. **Navigation:** `j/k:move`, `[ ]:lists`, `←/→:workspaces`.
  5. **Pane controls:** `c:chart`, `S:sort`, `r:refresh`, `i:interval`.
  6. **Global shortcuts:** `n:notes  T:theme  q:quit`.

  When the terminal is too narrow to show all groups, entire groups are dropped from least to most important—individual hints are never cut in half. Every omitted shortcut remains listed in `?` help. `Ctrl-K:commands` leads every hint line outside a modal. See `?` or the [Keys reference](#keys-reference) for full descriptions.
- **Modals:** Floating overlays for the command palette, theme picker, instrument search, order and GTT tickets, confirmations, order detail, the alert form, funds breakdown, event log, notes, and help. Modals stack cleanly (for example, order ticket → review confirmation, or notes → delete confirmation).

---

## Getting around

- **Switch workspaces:** Press `1` through `6` (`7` through `9` open [the ones you made](#your-own-workspaces)), cycle with `←` and `→`, or click a workspace tab in the header.
- **Workspace picker:** Press `` ` `` to open a list of all workspaces with their number keys and constituent panes. Navigate with `j`/`k`, arrow keys, or the scroll wheel; click a row, press `Enter`, or press a number key to switch; press `n` to make a new workspace, or `Esc` to close.
- **Switch panes:** Press `Tab` and `Shift-Tab` to move focus between panes in the active workspace, or click anywhere inside a pane. The focused pane has an accented border and a `>` before its title.
- **Zoom a pane:** Press `z` to expand the focused pane to the full workspace area. Press `z` again to restore the split layout. Each workspace keeps its own zoom when you switch away, and after a restart.
- **Resize panes:** Drag the border between two panes with the mouse. Divider positions are persisted to `tui.json`. Press `=` to put the borders of every built-in workspace back to their default proportions. In a workspace you made, `=` gives both sides of each border the same space.
- **Move selection:** Press `j`/`k` or `↓`/`↑` to move up and down tables. Press `g` and `G` to jump to the first and last row (except in Watch and Holdings, where `g` opens a GTT ticket).
- **Refresh data:** Press `r` to refresh the focused pane from Kite (on the Alerts pane, `r` toggles the selected alert and `R` refreshes).
- **Help overlay:** Press `?` to view all keyboard shortcuts for the focused pane. Scroll with `j`/`k`, `PageUp`/`PageDown`, and `g`/`G`. Close with `?`, `q`, or `Esc`.
- **Funds modal:** Press `F` to open the full equity and commodity margin breakdown (`available` and `utilised` figures behind the header's summary number).
- **Privacy mode:** Press `H` to hide your account figures while you share the screen, and `H` again to show them.
  - It masks your funds, quantities, average prices, values and P&L in every pane, the quantity of each order, GTT and alert basket, and the position marks on the option chain. The header shows `privacy on` when it has room.
  - Symbols, market prices, and the prices of orders and GTTs stay visible. A table sorted by value or P&L keeps its order, and a closed position still looks closed.
  - Order tickets, forms and reviews still show their figures, because you check them before you send. So do your notes and messages from Kite, such as the reason an order was rejected.
  - The choice is saved in `tui.json`, so the TUI starts the way you left it.
- **Event log:** Press `Ctrl-L` to inspect the session's message history (newest first), including messages that have left the bottom bar. A message about a failed order, GTT, alert, conversion or watchlist change stays in the bar until you press a key or click, for at least 5 seconds after any open window closes. Background messages, such as a failed refresh, go only to the log until then. Scroll the list with `j`/`k`/`g`/`G`/`Home`/`End` and scroll the selected message's detail with `PgUp`/`PgDn` or the wheel. Close with `Ctrl-L` or `Esc`.
- **Theme picker:** Press `T` to preview and switch colour themes. See [Themes](#themes).

**Mouse support:** Click workspace tabs, table rows, column headers (to sort by that column), section labels, option-chain legs, modal list rows, form fields, or positions inside an open note (to place the cursor). Click any key hint in the bottom bar to trigger that shortcut. Drag pane borders to resize splits, and use the scroll wheel to scroll the list or panel under the pointer one row per notch.

**Colours and column fitting:** Gains, buys, and bids render in green; losses, sells, and asks render in red. When a table column does not fit the available pane width, the TUI hides the entire column rather than truncating numbers. In Watch, Positions, Holdings, Movers and MF, a percentage too wide for its column drops its decimals, and from 1,000,000% uses `M` (for example, `+1.2M%`).

**Small terminals:** Below 120 columns or 30 rows, a workspace renders only its focused pane across the full body. The pane title indicates how many sibling panes are hidden, and `Tab` cycles through them. A workspace you made does this only when its own panes do not fit.

---

## Workspaces and panes

The six built-in workspaces have a fixed arrangement of panes, and you can [build your own](#your-own-workspaces). Every pane maintains its own cursor position, sort order, scroll offset, and batch marks independently.

| Key | Workspace | Panes |
| --- | --- | --- |
| `1` | **Overview** | Positions and Holdings snapshots, Indices, Movers |
| `2` | **Trading** | Watch on the left; Chart above Depth and Open orders on the right |
| `3` | **Portfolio** | Positions above Mutual Funds (MF) on the left; Holdings above Funds on the right |
| `4` | **Option Chain** | Option Chain on the left; underlying spot Chart above the selected contract's Leg chart on the right |
| `5` | **Orders** | Orders on the left; GTT above Alerts on the right |
| `6` | **IPO & Bids** | Bids |

The **Open orders** pane in the Trading workspace and the **Orders** pane in the Orders workspace read the same order book as two independent views. Open orders lists only open and pending orders. The Orders workspace lists all of today's orders. Sorting, marking, or scrolling one does not affect the other.

### Your own workspaces

Up to three workspaces of your own sit after the built-in ones, on `7`, `8` and `9`.

- **Make one:** Type `:workspace new NAME`, or press `Ctrl-K` and pick **New workspace…**. Then pick what it starts with: a copy of the workspace on screen, or a template.
- **Change its panes:** Focus a pane, press `Ctrl-K` and pick **Add pane to the right…**, **Add pane below…**, **Replace pane…** or **Remove pane**. The same commands are `:pane right NAME`, `:pane below NAME`, `:pane replace NAME` and `:pane remove`. Adding a pane that is already on screen moves it, and replacing with one swaps the two.
- **Resize:** Drag the border between two panes, as in any workspace.
- **Rename or delete:** `:workspace rename NAME` and `:workspace delete` act on the workspace on screen. Deleting one leaves the others on their keys.

| Template | Panes |
| --- | --- |
| **Trade** | Watch on the left; Chart above Positions and Orders on the right |
| **Invest** | Holdings above MF on the left; Watch above Funds on the right |
| **Scalper** | Option chain on the left; Leg chart, Positions and Open orders on the right |
| **Simple** | Watch and Chart |
| **Blank** | Watch alone, to build from |

A workspace shows each pane once. A pane is the same one everywhere: its cursor, sort order and chart interval carry over between workspaces, and each chart follows the pane it follows in the built-in workspaces. For example, **Chart** follows Watch even when Watch is not on screen, and the two option charts follow the option chain. Jumping to a pane (`:positions`, `A`) stays in your workspace when it has that pane.

A name can be 20 characters long. The built-in workspaces cannot be changed; copy one instead. A copy of Overview has its four panes without the summary tiles.

### Overview

The default workspace at session start. It is strictly read-only.

- **Summary tiles:** Four header tiles showing portfolio value, day P&L, total P&L, and available funds.
- **Positions and Holdings snapshots:** Press `[` and `]` to switch focus between the two snapshots, and press `Enter` to jump to the selected instrument in the Portfolio workspace. The focused snapshot is titled `> Positions (N)` with an accented border. Clicking inside a snapshot focuses it; clicking a row also selects that row.
- **Indices:** Displays the index instruments present in the Trading workspace's active watchlist. To add one, press `Ctrl-K`, type its name (such as `NIFTY 50`), select it and press `Enter`; the TUI then shows it in Trading. With this pane focused, `r` also reloads the watchlist.
- **Movers** shows up to five gainers and five losers by default. Focus the pane and press `Ctrl-P` to search Kite's screener presets. For example, type `quality`, select **Quality Compounders** with the arrow keys and press `Enter`. The pane shows up to 10 matches in Kite's ranking order. When they do not all fit, scroll with `j`/`k`, `g`/`G` or the wheel.
  - Press `p` for the next preset or `Shift-P` for the previous one. Choose **Gainers + Losers** to restore the default view. Press `r` to refresh.
  - Press `u` to cycle through `Nifty 50` (default), `Nifty 100`, `Nifty 500`, `Nifty F&O Stocks` and `All (any volume)`. Changing presets keeps the current universe. The pane covers NSE only. The unfiltered view can include suspended or untraded stocks with extreme percentage changes on zero volume.
- **Account summary strip:** Shows item counts such as `Positions 12 (5 open)`, `Orders 3 (1 open)`, `Holdings 40`, and `GTT 2`. On narrower terminals, this condenses to `Pos 5/12  Ord 1/3  Hold 40  GTT 2` (`open/total`). Counts that have not finished loading display `?`, never `0`.
- **Responsive layout:** With 28 or more rows, the summary tiles and account strip render with borders; with fewer rows, borders compact to give more vertical space to the snapshots. Below 12 rows or 70 columns, Indices and Movers are hidden and only the focused snapshot is drawn (`[`/`]` or `Tab` switches between them).

### Trading: Watch, Chart, Depth, Open orders

**Watch** displays your active watchlist: symbol, LTP, day change (`%` and absolute), high, low, volume, and trend. Prices flash green or red as ticks arrive.

- **Trend:** `TREND` is a sparkline of the LTP over the last 5 minutes, one bar per 30 seconds, scaled between the lowest and highest price it shows. A range under 0.2% of the price is not stretched to full height. It uses only prices received since the TUI started, so it stays blank until it has 4 bars. Time without a live ticker, time while the exchange is closed, and time spent on another watchlist are gaps. It is the first column hidden in a narrow pane, or when it would clip a symbol; press `z` to zoom.
- **Add and remove:** Press `/` to search and add an instrument (see [Instrument search](#instrument-search)). Press `d` to remove the selected row. Both actions are sent to your Kite account immediately without confirmation, and the row updates once Kite confirms the change.
- **Manage lists and order:** Press `[` and `]` to switch between watchlists. Press `w` to open the command palette pre-filled with `wl ` to switch or create a list. Press `J` and `K` to move the selected row down or up within its group. See [Watchlists](#watchlists).
- **Tickets and alerts:** Press `b` or `s` to open the order ticket, `g` for the GTT ticket, or `a` for the price-alert form on the selected instrument.
- **Refresh:** Press `r` to reload watchlists from your account (picking up changes made on Kite Web or Kite mobile).
- **Alert indicator:** A bell icon (`🔔`) next to a symbol indicates one or more price alerts on that instrument—rendered in the warning colour while at least one alert is enabled, and dimmed when all alerts for that symbol are disabled.
- **Indices:** Index rows (such as `NSE:NIFTY 50`) stream price ticks without volume or market depth. Attempting to open an order or GTT ticket on an index is rejected with `indices are not tradable`.

**Chart** and **Depth** always track the instrument selected in **Watch**. Moving the cursor in the **Open orders** pane does not change the charted or depth instrument.

- **Chart:** Renders historical and live candlesticks for the selected watchlist row. See [Chart](#chart).
- **Depth:** Renders the 5-level bid and ask ladder (price, quantity, order count) along with lower circuit (`LC`) and upper circuit (`UC`) limits beneath the bid and ask totals. The limits are read again every 5 minutes, after a reconnect, and when you press `r` on Depth or the watchlist.
- **Full-screen Depth & Quote:** Pressing `Enter` or `z` on Depth expands it to fill the workspace and adds a quote summary above the ladder: OHLC values plus visual range bars for circuit limits and the day's high-low range (plus the 52-week range, `52wk`, once the `1D` chart interval has been loaded for that instrument; an instrument with a shorter history shows the weeks it covers, such as `23wk`). Press `Enter` or `z` again to restore the split layout.

**Open orders** shows your open and pending orders: timestamp, symbol, side, order type, product, quantity (`filled/total`), price, trigger price, and status (colour-coded by status). Orders are listed newest first. An order leaves the pane when it completes, is cancelled, or is rejected; press `5` for the Orders workspace, which lists all of today's orders.

- **When the selected order leaves:** The pane highlights nothing, and `x`, `m`, `Space`, and `Enter` ask you to select another order. They never move to the next order on their own. Once the pane has been empty, the next order to arrive is selected.
- **Cancel:** Press `x` to cancel the selected open order after confirmation. Press `Space` to mark individual open orders or `Ctrl-A` to mark all open orders, then press `x` to cancel the marked batch.
- **Modify:** Press `m` on an open order to open the order ticket in modify mode.
- **Inspect and sort:** Press `Enter` to view full order details and state history, and scroll them with `j`/`k`, `PgUp`/`PgDn` or the wheel. Press `S` to cycle the sort order (`time`, `status`, `symbol`). Press `c` to open an inline candlestick chart for the order's instrument.
- **Live updates:** The pane polls every 5 seconds and immediately after any order action. In addition, real-time order updates over the WebSocket display an `order update: SYMBOL STATUS` toast and refresh orders and positions, at most every 2 seconds. An update to a `CNC` or `MTF` order refreshes holdings too.

### Portfolio: Positions, MF, Holdings, Funds

**Positions** displays your open and closed positions for the day: product, symbol, net quantity, average price, live LTP, live P&L, day P&L, and change `%` from the average price (Kite Web's `Chg.`; a short shows a price fall as negative). `DAY P&L` is Kite's `m2m`, which measures quantity carried overnight from the previous close. It is the first column hidden in a narrow pane; press `z` to zoom. A summary header above the table shows total P&L (Kite's `pnl`, including carried-forward derivatives positions) broken down into realised and unrealised P&L, plus today's P&L when the pane is wide enough, alongside the `open/total` position count. A closed position (net quantity `0`) counts entirely as realised, and its symbol and P&L are greyed out.

- **Exit:** Press `x` to open an order ticket for the opposite side, filled in with the position's full quantity and product. Nothing is sent until you confirm the review. `x` does nothing on a closed position. Exit a cover order (`CO`) position by cancelling its open order in Orders.
- **Trade:** Press `b` or `s` to open the order ticket with the position's quantity and product. An open `CO` position has no ticket, because the ticket cannot send its product.
- **Convert product:** Press `c` to open the position conversion modal (for example, `MIS` to `CNC` or `NRML`).
- **Chart:** Press `Enter` to open an inline candlestick chart for the selected position; press `Enter` or `Esc` to close it. The instrument does not need to be in a watchlist.
- **Alerts and sorting:** Press `a` to create a price alert for the selected position. Press `S` to cycle the sort column (`P&L`, `quantity`, `chg %`, `symbol`).
- **Grouping:** Press `u` to group positions by underlying, press it again to split each underlying by expiry, and once more to turn grouping off. Each group has a header with its position count and its live P&L and day P&L totals. Open positions without an average price are counted but left out of the totals. The sort applies inside each group. Sorting by `P&L` also ranks the groups by their totals, `symbol` ranks them by name and expiry, and the other sorts rank a group by its first position. `Others`, for contracts missing from the instrument list, is always last. The cursor skips headers, so every key acts on the highlighted position. Rows stay ungrouped until the instrument list has loaded, and the pane title says so.
- **Collapse groups:** Press `U` to show only the group headers, and `U` again to show the positions. The cursor then moves between groups. Order, alert and chart keys do nothing until you expand the groups, because no position is on screen. The TUI starts with groups expanded.
- **Live streaming:** Positions and holdings subscribe to WebSocket LTP ticks automatically, so P&L updates in real time even for instruments not present in your watchlist. Kite streams at most 3,000 instruments; holdings beyond that show the price from the last refresh.

**Holdings** displays your demat equity holdings: symbol, quantity, average cost, live LTP, current value, P&L, change `%` from the average cost (Kite Web's `Net chg.`), and day `%`. The pane title displays total holdings value, total P&L, and day P&L (omitting summary figures if the pane is too narrow rather than truncating them). Discrepant or unpriced holdings display `N/A` and are excluded from portfolio totals, matching Kite Web. The pane refreshes every 30 seconds.

- **Trade:** Press `b` or `s` to open the order ticket. Pressing `s` pre-fills the free (unpledged) quantity. With only pledged shares the quantity stays empty for you to type, and with none left to sell `s` and `g` say so.
- **GTT stop-loss / target:** Press `g` to open a `SELL` GTT ticket pre-filled with the holding's free quantity.
- **MTF filter:** Press `u` to list only MTF holdings, with their MTF quantity and average price, and press it again to list everything. Tickets opened from the filtered list use the `MTF` product and quantity. The full list shows one average price for all the shares of a holding.
- **CDSL authorisation and alerts:** On the Holdings pane, `a` opens the CDSL TPIN/OTP authorisation flow (for accounts requiring sell consent), `B` opens the price-alert form for the selected holding, and `A` jumps to the Alerts workspace pane.
- **Sort and chart:** Press `S` to cycle the sort order. Press `c` to toggle an inline candlestick chart.

**MF** displays your mutual fund holdings: fund name, units (pledged units included), average NAV, current NAV, invested amount, current value, P&L, net return `%`, and day change `%`. This pane is read-only and refreshes alongside equity holdings (every 30 seconds by default). Press `S` to cycle the sort order (`name`, `value`, `P&L`, `day change`). To view mutual fund orders, SIPs, or fund factsheets, use the [`kite mf`](mutual-funds.md) CLI commands.

**Funds** displays the equity and commodity margin tables side by side. A dash is a figure that Kite did not send. If a refresh fails, the title says `old` and gives the time of the figures below it. Pressing `F` from anywhere in the TUI opens the same breakdown in a modal.

`Tab` moves focus through Positions, MF, Holdings, and Funds.

### Option Chain

Builds a call/put strike ladder for a single underlying and expiry using the cached instrument master (requiring no extra HTTP calls to build the ladder).

- **Select underlying:** Press `u` to cycle through built-in index underlyings (`NIFTY`, `BANKNIFTY`, `FINNIFTY`, `MIDCPNIFTY`, `SENSEX`, `BANKEX`). Press `/` to search for any stock or index with options; if the chosen instrument has no option contracts, the TUI notifies you and keeps the current chain. MCX and NCO list options under the same names, so for commodities the chain shows the exchange of the contract you pick, such as `GOLD MCX`.
- **Navigate strikes and expiries:** Press `[` and `]` to switch expiry dates. Press `h` and `l` to focus the Call (`CE`) or Put (`PE`) side. Press `j` and `k` to move across strikes.
- **Trade or alert on a leg:** Press `b` or `s` to open an order ticket for the focused option contract at the selected strike. The ticket starts with the product and order type you [last sent](#order-ticket) for futures and options. Press `a` to set a price alert on that option leg.
- **Live streaming:** While the Option Chain workspace is visible, the underlying spot and the expiry's call and put contracts stream in `full` mode (providing live LTP, volume, OI, and bid/ask). Subscriptions populate outward from the at-the-money (ATM) strike up to Kite's 3,000-instrument WebSocket limit.
- **Open positions:** A strike shows `+P` when you are long and `-P` when you are short, to the left of the strike for the call and to the right for the put. Quantities held under several products are added up; if they cancel out while still open, the strike shows a plain `P`. Closed positions are not marked. The marks update whenever positions refresh.
- **Open interest in lots:** Press `o` to show open interest in lots, with the columns headed `OI LOTS`, and `o` again for quantity. The choice is saved in `tui.json`.
- **Strike order:** The lowest strike is on top. Press `S` to put the highest on top, and `S` again to go back. The choice is saved in `tui.json`.
- **ATM centring:** Whenever the ladder is rebuilt (on underlying or expiry change), the selection centres on the ATM strike. After that, the rows scroll only when the selection reaches the top or bottom edge. Without a price for the underlying, as in MCX chains, no strike is marked ATM and the selection starts in the middle.
- **Charts:** The upper **Chart** pane plots the underlying spot. The **Leg chart** below it plots the contract at the selected strike and side, and names it in the title. Its candles load at once, except while you move quickly through strikes: then only the first and the one you stop on load. Nothing loads while the leg chart is hidden. Press `c` to go to the leg chart and `c` again to return to the chain. On a small terminal, which shows one pane at a time, or with either pane zoomed, this swaps the two.

### Orders: Orders, GTT, Alerts

- **Orders:** All of today's orders, including completed, cancelled, and rejected ones, with the same shortcuts and batch cancellation controls as the Trading workspace's Open orders pane. Open orders are sorted ahead of completed orders at the same timestamp.
- **GTT:** Lists all Good Till Triggered rules on your account. `LTP` is the live price of an `active` trigger, or `.` until one arrives. Press `m` on an `active` trigger to modify it in the GTT ticket. Press `x` to delete the selected trigger after confirmation. Press `Space` to mark triggers or `Ctrl-A` to mark all of them, then press `x` to review and delete the marked batch. A checkbox column appears once a trigger is marked. Kite deletes one trigger per request, so the batch goes one by one and the message names any trigger that failed. Press `S` to cycle the sort order. The pane refreshes every 60 seconds. New GTT triggers are created with `g` from the Watch or Holdings panes.
- **Alerts:** Lists all server-side price alerts on your Kite account: name, symbol, condition, status, disable reason (if disabled by Kite), trigger count, alert type (`SIMPLE` or `ATO n` for an Alert-to-Order with `n` basket items), and creation date. Selecting an `ATO` alert displays its basket of orders in a sub-panel below the table. Press `Space` to mark alerts or `Ctrl-A` to mark all of them, then press `d` to review and delete the marked alerts in one request. A checkbox column appears once an alert is marked. See [Price alerts](#price-alerts).

### IPO & Bids

- **Bids:** Displays IPOs, government securities (G-Secs), auctions, corporate actions, and Social Stock Exchange (SSE) IPOs. Press `[` and `]` (or click a section tab) to switch sections:
  - The **IPO** section lists ongoing issues first, followed by pre-apply, upcoming and closed issues. Upcoming issues are in opening order. `TBA` means the dates haven't been announced. The IPO widget returns up to 20 issues across all statuses. For issues listed only in the widget, `QTY` and `MIN AMT` stay blank until the bids API provides the minimum quantity.
  - Press `a` to switch between IPO issues and your submitted applications.
  - Select an upcoming IPO and press `Enter` to open its details page on Zerodha. If the link is missing or you select any other row, `Enter` opens the active section on Kite Web.
  - Press `s` in the **Auctions** section to open a pre-configured `SELL` / `CNC` / `LIMIT` / `DAY` order ticket for the selected auction holding.
  - Press `r` to refresh the active section.

---

## Watchlists

Watchlists in the TUI are your live Kite account watchlists—the exact same lists shown on Kite Web and the Kite mobile app. The TUI fetches them at startup and stores no separate local watchlist copy. Every edit is sent to Kite immediately without confirmation (except `:wl delete`, which prompts first). Adding an instrument in the TUI reflects on your phone right away; changes made in the Kite app appear in the TUI when you press `r`.

- **Switch, create, rename, delete:**
  - Press `[` and `]` to cycle through your watchlists in account order.
  - Run `:wl NAME` in the command palette to switch to the list named `NAME`, creating it on your account if it does not exist.
  - Run `:wl rename NAME` to rename the currently open watchlist.
  - Run `:wl delete` to delete the open watchlist after confirmation (including the last remaining watchlist).
  - Press `w` on the Watch pane to open the command palette pre-filled with `wl `.
- **Duplicate watchlist names:** Kite allows multiple watchlists to share the same name. When duplicates exist, switching by name requires disambiguation: the command palette lists each matching watchlist alongside its numeric ID so you can pick the exact one, or you can run `:wl ID` directly. Creating a new named watchlist requires the watchlist catalog to have loaded cleanly first.
- **Optimistic vs. confirmed updates:**
  - **Add (`/`) and remove (`d`):** Sent to Kite first; the row appears or disappears on screen only after Kite confirms the write and returns the updated list. Only one mutation is allowed in flight per list at a time (indicated in the pane title). If a write fails, the pane restores the server state.
  - **Reorder (`J`/`K`):** Moves the row immediately on screen and dispatches the update in the background. If you press `J` or `K` again while a reorder request is already in flight, the row continues moving smoothly on screen and a single follow-up request syncs the final order. If the server rejects the reorder, the list reverts to the server's order. The cursor stays on the moved instrument, or on the row you have moved it to since.
- **Watchlist groups:** A watchlist with more than one group shows each group's name and size above its instruments, in the same order as Kite Web. The name has the colour you gave the group there. Empty groups are left out. A new instrument joins the group of the selected row, and `J`/`K` moves an instrument within its group. Create, rename and delete groups on Kite Web.
- **Curated lists:** Kite's built-in curated watchlists are marked `read-only` in the pane title and reject all edits.
- **Error and staleness handling:** The pane explicitly indicates whether it is loading, failed (`r` to retry), on an account with zero watchlists, or viewing an empty list. A list you opened earlier in the session shows its rows at once, marked `refreshing…`, and edits are blocked until the current copy loads. If a background refresh fails after a watchlist has already loaded, existing rows stay on screen marked `stale`, and edits are blocked until a fresh read succeeds.
- **Persistence:** `tui.json` remembers the last open watchlist per user ID, falling back to the first watchlist if the saved list no longer exists.

---

## Instrument search

Press `/` on the Watch or Option Chain pane to open the instrument search modal. Search performs a fuzzy character-order match against both trading symbols and company/contract names in the local instrument cache, ranking exact prefix matches first. Prefix your query with an exchange (such as `NSE:`) to filter by exchange. Press `Enter` to add the selected instrument to the active watchlist (or load its option chain in the Option Chain workspace).

If the instrument master fails to load, the search modal displays the error and remains open. The TUI tries again after 5 seconds, 30 seconds, 2 minutes, then every 5 minutes until it succeeds; press `Ctrl-R` to retry at once. New and modified orders, GTT triggers, and ATO basket items also need the exact tick and lot sizes from the instrument master. Their forms do not open until it has loaded, or for an instrument it does not list.

The instrument master is cached locally at `~/.cache/kite/instruments.json` (see [Market data — The cache](market-data.md#the-cache)). The TUI loads it asynchronously in the background, downloads it again when the file is older than the most recent 07:00 IST daily publication, and does the same at 07:00 IST if it is open then.

---

## Order ticket

Pressing `b` (buy) or `s` (sell) on an instrument row opens the order ticket modal:

```text
┌ BUY NSE:INFY ────────────────────────────────────────────────┐
│ LTP 1523.40  ·  lot 1  ·  tick 0.05                          │
│                                                              │
│ ▶      Qty   10                                              │
│       Type   MARKET  LIMIT  SL  SL-M                         │
│      Price   1523.40                                         │
│    Trigger   n/a                                             │
│    Product   CNC  MIS  NRML  MTF                             │
│   Validity   DAY  IOC  TTL                                   │
│   TTL mins   5                                               │
│  Autoslice   off  on                                         │
│    Variety   regular  iceberg                                │
│                                                              │
│   Enter to review - nothing is sent yet                      │
└──────────────────────────────────────────────────────────────┘
```

- **Field navigation and stepping:** Press `Tab` and `Shift-Tab` to move between fields. Press `↑` and `↓` to increment or decrement numeric values: quantity steps by the contract's lot size, price and trigger step by the tick size, `TTL mins` steps through Kite's supported minute values, and iceberg legs step by `1`. Press `←`/`→` or `Space` to change a selector row. In a number, `←`/`→` and `Home`/`End` move the cursor, `Backspace` and `Delete` remove a digit there, and typing goes in at the cursor. The same keys edit the numbers of the alert, basket order and position conversion forms.
- **Contextual fields:** Fields that do not apply to the current selection remain visible for layout stability but are skipped during `Tab` navigation (`Price` for `MARKET` and `SL-M` orders, `Trigger` for `MARKET` and `LIMIT` orders, and `TTL mins` unless validity is `TTL`).
- **Lot and tick validation:** The subtitle displays the instrument's lot size and tick size. Quantities must be multiples of the lot size and prices must be multiples of the tick size; invalid inputs are flagged before you can proceed to the review screen.
- **Defaults:** `Price` initialises to the current LTP. `Product` defaults to `CNC` for equities and `NRML` for futures and options (customisable via `default_product` in `tui.json`), offering only products valid for that exchange and segment.
- **Last sent values:** After you send a new order, the next ticket starts with its product, order type, validity, and Autoslice setting, until you quit. Equity, futures and options, commodity, and currency orders are remembered separately. After an `SL` or `SL-M` order, the type goes back to `LIMIT`. Tickets opened from Positions or Holdings keep the product you hold, but start with the remembered order type, validity, and Autoslice setting. Sending one updates all the remembered values, including the product. Pressing `Esc` discards a ticket, and nothing in it is remembered.
- **Freeze quantity, Autoslice, and Iceberg:** Entering a quantity above the exchange's freeze limit automatically enables `Autoslice` so Kite splits the order into child orders rather than having the exchange reject it. `Variety` offers `iceberg` (2 to 50 legs) for new orders on supported exchanges (all except `MCX`, `NCO`, and `BCD`), as a `LIMIT` or `SL` order. Order modifications do not use Autoslice or Iceberg.
- **Market protection.** New MARKET and SL-M orders use automatic protection. Select **CAS** on a regular NSE or BSE MARKET ticket to omit protection during the closing auction. [Closing auction API rules](https://kite.trade/forum/discussion/16440/closing-auction-session-cas-revised-timings-and-api-changes)
- **Modify mode:** Pressing `m` on an open order opens the ticket with only `Qty`, `Type`, `Price`, and `Trigger` editable. `Product` and `Validity` are shown dimmed and read-only because Kite does not permit changing them on an open order. Changing the type to `MARKET` or `SL-M` adds automatic market protection, with the same **CAS** choice as a new order. An order that keeps its type keeps the protection it has.
- **Review and confirmation:** Pressing `Enter` on the ticket **never sends the order immediately**. It opens a review screen displaying the exact order parameters alongside a live margin and brokerage/charges preview fetched from Kite. Press `y` (or `Enter` on the confirm button) to transmit the order, or `Esc` to return to the ticket. When a review or confirmation is taller than the terminal, `j`/`k`, the arrow keys, `g`/`G`, `PgUp`/`PgDn` and the wheel scroll it. A held `Enter` is ignored: if it comes again within 2 seconds, the TUI waits a quarter of a second to see that it stops, and then sends. The first `y` counts at once. A double-click on `Review` does not send: a click on the confirm button within a second of another in the same place does not count.
- **Changes while a ticket is open:** A ticket that closes a position, or sells a holding or an auction holding, goes back to its fields with a message if the quantity you hold changes before you send it. A modify ticket does the same if the order's quantity, type or price changes elsewhere, or anything in a GTT you are modifying. Your entries stay as they were; check them and review again. An order you modify must keep a quantity above what has already filled. Cancel it to drop the rest.
- **Result feedback:** When Kite accepts the order, the TUI displays the new order ID in the message bar. If Kite rejects the request, the TUI displays Kite's rejection reason. When Kite answers that a `regular` order must be an after-market order, the order is not placed. The TUI opens the review again with **Variety** `AMO`, and sends it only when you confirm. It takes no confirmation in the first 2 seconds, as the review comes up by itself. `Esc` returns to the ticket. If another window is open by then, a message says that the order was not placed.

---

## GTT ticket

Press `g` on a Watch or Holdings row to open the Good Till Triggered (GTT) ticket to create a trigger, or press `m` on an active row in the GTT pane to modify it (titled `MODIFY GTT <id>`). The GTT ticket renders with a yellow warning border so you can immediately distinguish a stored trigger from an immediate order ticket.

- **Fields:** `Qty`, `Side`, `Price`, `Trigger`, `Product`, `GTT type` (`single` or `OCO`), and `Trailing`. The ticket creates triggers that place `LIMIT` orders, so it has no order type or validity. A saved GTT that places another type can be edited only on Kite Web.
- **Two-leg (OCO) triggers:** Setting `GTT type` to `OCO` sets a stop loss and a target. A `SELL` has its stop loss below the current price and its target above; a `BUY` is the other way round. A `BUY` OCO is available only for F&O contracts, so NSE and BSE tickets refuse it. The trigger, limit and quantity already in the ticket become the leg on their side of the current price, and the other leg is suggested. A limit you haven't set follows its trigger; verify both legs before saving. A trigger or limit you clear on its own stays empty until you type one. Going back to `single` keeps the leg you started with. The current price must be between the two triggers.
- **Holdings and MTF awareness:** Opening a `SELL` or `GTT` ticket from an MTF-only holding pre-selects the `MTF` product and your MTF quantity. Holdings with both `CNC` and `MTF` quantities default to the available `CNC` quantity. GTT tickets for NSE and BSE stocks offer `CNC` and `MTF`; derivative GTT tickets always use `NRML`. Modifying a GTT keeps its product.
- **Trailing GTT:** Available for `SELL` triggers (both single-leg and OCO), adding a trailing distance in price points. Switching the side to `BUY` disables trailing automatically. A saved trailing `BUY` GTT can be edited only on Kite Web.
- **Live price:** Kite uses the last price to decide whether a single trigger waits for a rise or a fall. Opening the ticket subscribes to the instrument. After a reconnect, you can still see the last known price, but the TUI waits for a new price for that instrument before you can save a GTT.
- **Review:** The review shows the last price (`LTP`) and, for a single trigger, whether it fires on a rise or a fall to the trigger. For a single trailing trigger below the last price, it adds the distance the trigger trails up by. If a single trailing trigger is above the last price, the review says so and does not state a direction. A trigger equal to the last price is refused before review. When you confirm a new or modified GTT, the TUI checks the latest price against each trigger. If each trigger is still on the same side of the price, the TUI sends the latest price with the orders you reviewed. If the price is at a trigger or has moved to the opposite side of it since review began, the TUI returns you to the ticket with your entries intact. Check the trigger values and review again. The new review uses the new price.

---

## Price alerts

**Price alerts live on your Kite account, not locally inside the TUI.** Kite evaluates the condition on its servers, fires the alert, and sends notifications. Consequently:

- Alerts continue monitoring the market after you quit the TUI.
- Alerts created on Kite Web or the Kite mobile app appear in the TUI automatically.
- Pressing `d` on the Alerts pane deletes the alert from your Kite account (after confirmation), removing it from Kite Web and mobile as well.
- You can create multiple alerts on the same instrument; only an exact duplicate of an existing simple alert condition is refused.

**Creating an alert:**

- Press `a` on a Watch row, a Positions row, or the focused leg of the Option Chain to open the alert form for that instrument. On the Holdings pane, press `B` (since `a` triggers CDSL authorisation).
- Pressing `a` on the Alerts pane, running `:alert` in the command palette, or selecting **New alert…** in the `Ctrl-K` menu prompts you to pick an instrument first. Running `:alert SYMBOL` opens the alert form for `SYMBOL` directly.
- The `Name` starts as the symbol. Press `Shift-Tab` when the form opens to change it. It must contain 1 to 100 characters.
- Choose the `Attribute`, `Operator`, and `Level`. Use `↑`/`↓` to step the level by tick size, `Space` or `←`/`→` to change selector values, `Enter` to save, and `Esc` to cancel.
  - For a **Simple** alert, pressing `Enter` creates or updates the alert on your account immediately without a separate confirmation screen.
  - For an **ATO** alert, pressing `Enter` opens a mandatory review screen first (see [Alert to order (ATO)](#alert-to-order-ato)).
- The `Level` field initialises to the attribute's current value when the form opens; typing a digit replaces the pre-filled number. Move the cursor first to correct that number instead.
- A level that the market already satisfies is refused locally because it would fire immediately, unless the alert is disabled. The TUI checks it when you press `Enter`, and again when you send a reviewed ATO. It needs a live price for that, which it may not have for an alert you edit.
- If an alert changes on Kite while you edit it, for example because it fires, the TUI refuses to save over that. Close the form and edit the alert again.
- Alerts on indices (such as `NIFTY 50`) are submitted under the `INDICES` exchange as required by Kite.

**Managing alerts:**

Press `A` from any pane to jump to the Alerts pane and refresh the alert list from Kite.

- **Edit (`e`):** Opens the selected alert in the alert form, where you can also rename it. Editing preserves the alert's current status—an alert that has already fired (and is therefore `disabled`) remains disabled after editing, which the form notes explicitly.
- **Enable / disable (`r`):** Toggles the selected alert between `enabled` and `disabled`. Simple alerts and alert disables take effect immediately. Enabling an **ATO** alert opens a confirmation modal displaying its condition and basket orders first, because enabling it arms live orders on your account. It is refused if the live price already meets the condition, as the orders would go out at once. If the alert changes on Kite while the modal is open, the TUI shows it again instead of enabling it. Concurrent toggles on the same alert are blocked while a request is in flight.
- **Trigger history (`Enter`):** Opens a sub-panel below the table listing every timestamp the alert fired and the market price at that moment. Scroll it with `PgUp`/`PgDn` or the wheel; `j`/`k` still move between alerts. Press `Esc` to close the history panel while staying in the Alerts pane.
- **Refresh (`R`) and sort (`S`):** Because `r` toggles the selected alert on this pane, refresh is bound to `R`. Press `S` to cycle the sort order. The Alerts pane refreshes automatically every 60 seconds, whenever you jump to it with `A`, and after every alert modification.

**When an alert fires:** The TUI does not evaluate alert conditions locally against the tick stream. Instead, whenever an Alerts refresh detects that an alert's `triggered_count` has increased during the current session, the TUI displays a notification in the message bar and rings the terminal bell (up to one poll interval after the server trigger). Historical trigger counts already present when the session starts do not fire notifications.

### Alert to order (ATO)

An Alert-to-Order (ATO) alert executes a basket of up to 20 orders on Kite's servers when the alert condition is met. Set the alert form's `Type` selector to `ATO` to build or edit an order basket (new ATO alerts start with an empty basket).

- **Basket controls:** Focus the basket section (`Tab` past the condition fields) and use:
  - `a` to add an order (selecting the instrument first)
  - `e` or `Enter` to edit the selected basket order
  - `d` to remove the selected order
  - `c` to duplicate the selected order
  - `[` and `]` to move the selected order earlier or later in execution sequence
  - `j`/`k` and `PgUp`/`PgDn`/`Home`/`End` to navigate the basket
- **Basket order fields:** Each basket item specifies `Side`, `Qty`, `Product` (`CNC`, `MIS`, `NRML`), `Type` (`MARKET`, `LIMIT`, `SL`), `Price`, `Trigger`, and `Validity` (`DAY`, `IOC`, or `TTL` except on `BFO`) on `NSE`, `BSE`, `NFO`, or `BFO`. Pressing `Enter` inside a basket item's editor returns the item to the basket—it never places an immediate order.
- **ATO review screen:** Pressing `Enter` to save an ATO alert opens a dedicated review screen detailing the alert's name, the trigger condition, resulting status, every order being armed, every order being removed, and two operational notes: Kite converts `MARKET` basket orders into price-protected `LIMIT` orders upon execution, and saving arms the basket on your account. Scroll a long review with `j`/`k`, `g`/`G`, `PgUp`/`PgDn` or the wheel. Press `Enter` to submit or `Esc` to return to editing. If Kite rejects the submission, the form remains open with Kite's error message so your hand-built basket is never lost.
- **Unsupported order varieties:** If an existing ATO alert created on Kite Web contains order parameters the TUI form does not edit (such as `co` or `iceberg` varieties, `MTF`, `SL-M`, disclosed quantity, GTT legs, tags, or unknown fields), the TUI preserves those items verbatim. You can reorder, duplicate, or delete them, and their row indicates that parameter editing requires Kite Web.
- **Converting ATO to Simple:** Changing an existing ATO alert's type to `Simple` deletes its order basket on your account, which is highlighted on the review screen.
- **Validation and safeguards:** Saving an ATO with zero basket items is refused (since Kite would silently downgrade it to a simple alert). Pressing `Esc` on a modified basket prompts for confirmation before discarding changes. ATO is not supported for conditions on `MCX`, `NCO`, `CDS`, `BCD`, or global indices excluded by Kite Web (such as `GIFT NIFTY`, `US500`, and `HANGSENG`).

---

## Chart

The **Trading** workspace includes a dedicated **Chart** pane, and **Option Chain** has two: the underlying spot and the selected contract. On the **Orders** and **Holdings** panes, pressing `c` opens an inline candlestick chart for the selected row's instrument across the workspace; press `c` or `Esc` (or switch workspaces) to close it. On **Positions**, `c` is bound to product conversion, so press `Enter` instead.

To chart an instrument that is not in a watchlist, press `/` on the Trading **Chart** pane, or run `Ctrl-K` → **Chart any instrument…** from anywhere, and pick it from the search. The Trading chart shows it until you pick a row in Watch, also the one already selected, or switch to another watchlist. Then the chart follows Watch again.

- **Expand (`C`):** Toggles whether the chart fills the entire workspace or shares the split layout with its sibling panes.
- **Interval (`i`):** Cycles the candle interval across `1m`, `5m`, `15m`, `1h`, and `1D` (with lookback windows of 7, 30, 90, 180, and 365 days, respectively).
- **Volume (`v`):** Shows or hides the volume histogram subplot beneath the candles.
- **Inspect candles (`h`/`l`):** Steps backward or forward one candle at a time, displaying that bar's timestamp, `O`, `H`, `L`, `C`, and volume in the chart header. The selected candle stays selected as new ones open.
- **Candle size:** Bodies are drawn to an eighth of a row, so a small move and a large one look different. A terminal cell cannot hold both a block and a wick, which can leave a small gap between them.
- **Live updates:** The rightmost candle updates in real time from incoming WebSocket ticks, and the current LTP renders as a horizontal price line with a tag on the vertical price axis.
- **Time axis:** Labels along the bottom axis adapt automatically to the interval and terminal width—showing clock times (`09:15`), session dates (`Thu20`), weeks (`24Aug`), months (`Sep`), or years (`2026`), stepping to coarser spacing rather than crowding or clipping labels.

### Pointing at a candle

- **Hover readout:** Move the mouse pointer over the candle area to inspect any historical bar: its timestamp, OHLC, volume, and bar offset (`N bars back`). The hovered bar's close price is tagged on the price axis with `C ` to distinguish it from the live LTP tag.
- **Scroll lock while hovering:** While the mouse pointer rests over the candles, live chart auto-scrolling pauses so the bar under your cursor does not shift. Moving the pointer off the chart restores the keyboard cursor state.
- **Click to pin:** Click a candle to pin the keyboard inspection cursor to that bar. You can then step from that bar with `h` and `l`; stepping past the newest bar returns the chart to `LIVE` mode.
- **Wheel isolation:** Mouse wheel events over the chart are ignored so scrolling never accidentally changes the selected instrument in an adjacent pane.
- **Narrow charts:** When horizontal space is tight, the header readout drops volume first, then `L`, `H`, and `O`, and finally the timestamp—prices are always shown in full or omitted cleanly.

### Indicators

Press `I` to cycle the technical indicator overlay: `none`, `SMA(20)`, `EMA(20)`, `BB(20,2.0)`, `RSI(14)`, and `MACD(12,26,9)`. The active indicator is saved to `tui.json`. One indicator is displayed at a time with standard periods:

- **Overlays (`SMA`, `EMA`, `Bollinger Bands`):** Plotted directly over the candlesticks on the price axis.
- **Oscillators (`RSI`, `MACD`):** Plotted in a dedicated 6-row subplot beneath the candles (automatically hidden if the main candle area would shrink below 5 rows).

---

## Notes

Press `n` from anywhere to open the local scratchpad and trading journal—useful for recording trade theses, price levels, or position notes. Notes are stored strictly on your local machine (`~/.config/kite/notes.json`) and require no network calls once the TUI is running, remaining accessible even if your network connection or session drops.

- **List navigation:** Press `j`/`k` to select a note, `g`/`G` or `Home`/`End` for the first or last one, `PgUp`/`PgDn` or the wheel to scroll the text of the selected note, `n` to create a note attached to the currently selected instrument (on Watch, Positions, Holdings, or Overview snapshots), `Shift-N` to create a general note without an instrument tag, `e` or `Enter` to edit the selected note, `d` to delete it (after confirmation), and `Esc` or `q` to close the pad. Instrument-linked notes store the exchange and trading symbol (`NSE:INFY`) so they survive contract rollovers.
- **Editor controls:** Inside the note editor, all printable keys insert text—**`Esc` is the only key that exits the editor**. `Enter` inserts a newline, arrow keys and `Home`/`End` move by full Unicode graphemes, `Delete` removes the character under the cursor, `Tab` inserts four spaces, and multi-line bracketed paste preserves line breaks.
- **Automatic saving:** Pressing `Esc` saves the note immediately (empty notes are discarded with a notice). Open edits are also flushed to disk automatically if you quit, log out, your session expires, or the process receives `SIGTERM` or `SIGHUP`. If a late save fails on exit, the error is printed after the terminal screen is restored.
- **File safety:** An empty or whitespace-only `notes.json` initialises an empty pad, and UTF-8 BOMs are accepted. If `notes.json` contains malformed JSON or cannot be read, the TUI refuses to overwrite it and warns you in the notes pad title.
- **Several windows:** A save keeps what other `kite tui` windows saved, and shows it in this window. If two windows change the same note, both versions are kept as separate notes.

---

## Command palette and action menu

Press `:` to open the command palette. Press `Tab` to autocomplete, `Enter` to execute the selected command, and `Esc` to close. `←`/`→`, `Home`/`End`, `Backspace` and `Delete` edit the text, as in instrument search and the theme filter. Commands are case-insensitive.

| Input | Action |
| --- | --- |
| `buy SYMBOL [QTY] [@PRICE]`, `b …` | Open a `BUY` order ticket pre-filled with the given symbol, quantity, and limit price. Your watchlist stays as it is |
| `sell SYMBOL [QTY] [@PRICE]`, `s …` | Open a `SELL` order ticket |
| `alert SYMBOL` | Open the price-alert form for `SYMBOL` |
| `alert` | Pick an instrument first, then open the price-alert form |
| `SYMBOL` | Search for `SYMBOL` to add it to the active watchlist or jump to it |
| `watch`, `positions`, `orders`, `holdings`, `mf`, `gtt`, `alerts`, `bids` (or unique prefix) | Jump directly to that pane |
| `overview`, `trading`, `portfolio`, `derivatives`, `invest`, `workspace NAME` | Switch to that workspace (`derivatives` opens Option Chain, `invest` opens IPO & Bids) |
| `workspace new NAME` | Make [your own workspace](#your-own-workspaces) |
| `workspace rename NAME`, `workspace delete` | Rename or delete the workspace on screen, if you made it |
| `pane right NAME`, `pane below NAME`, `pane replace NAME`, `pane remove` | Change the panes of a workspace you made |
| `auction` | Open the Bids pane (use `[`/`]` to switch to the Auctions section) |
| `wl NAME` | Switch to the account watchlist named `NAME`, or create it if it does not exist |
| `wl rename NAME` | Rename the currently open watchlist on your account |
| `wl delete` | Delete the currently open watchlist from your account (after confirmation) |
| `theme [NAME]` | Open the theme picker, or apply a matching theme by prefix |
| `q`, `quit`, `exit` | Quit the TUI |

- **Symbol syntax:** Symbols can be bare (`infy`) or exchange-prefixed (`nse:infy`). In `buy` and `sell` commands, the symbol is a single token (multi-word index names like `NSE:NIFTY 50` work in search and alerts, while indices are not tradable in orders anyway).
- **Alert vs. Alerts pane:** Typing `alert` creates a new alert; typing `alerts` (or short prefixes `a` / `al`) navigates to the Alerts pane.
- **Safe completion and selection:**
  - **`Tab` only completes text; only `Enter` runs a command.** For example, `bu` completes to `buy `, `theme dra` completes to `theme dracula`, and `sell nse:inf 10 @ 1520` completes the symbol token while preserving the quantity and price arguments.
  - **Ambiguous symbols wait for explicit choice:** Because `INFY` trades on both `NSE` and `BSE`, the palette never guesses an exchange—`Tab` and `Enter` wait until you highlight a specific row using `↑`/`↓`, `Ctrl-N`/`Ctrl-P`, the scroll wheel, or a mouse click.
  - **Mouse clicks only select:** Clicking a suggestion row highlights it without executing it, preventing an accidental double-click from opening or confirming an order.
  - **Inline syntax and validation:** The second line of the input displays expected arguments or validation errors (for example, `buy SYMBOL [QTY] [@PRICE]`, `Quantity must be 1..4294967295`, or `Price must be finite and > 0`). Invalid inputs cannot be executed.

**Action menu (`Ctrl-K`):** Opens the same modal with an empty query, presenting contextual actions organised by group:

- **Suggested:** Refresh, instrument search, new alert, theme picker, notes, and help.
- **Switch workspace:** Every workspace with its number key, and **New workspace…**.
- **Change workspace:** Add, replace and remove panes, rename and delete. Only in a workspace you made.
- **Panes:** All panes belonging to the active workspace (including panes hidden on narrow terminals).
- **View:** Hide or show account figures, toggle chart, cycle interval, and toggle volume—plus contextual controls where visible (chart indicator, movers universe, alert trigger history on Alerts, and **Create or switch watchlist…** on Watch).
- **App:** Show settings file path, log out, and quit.

Menu items that would modify a persistent setting without any visible effect on the current pane are omitted so you never make a blind change.

---

## Keys reference

Press `?` anywhere in the TUI to view the contextual shortcut list for the currently focused pane.

### Global

| Key | Action |
| --- | --- |
| `1` – `6` | Switch workspace (`Overview`, `Trading`, `Portfolio`, `Option Chain`, `Orders`, `IPO & Bids`). |
| `7` – `9` | Switch to a workspace you made |
| `→` / `←` | Next / previous workspace |
| `Tab` / `Shift-Tab` | Next / previous pane in the active workspace |
| `` ` `` | Open the workspace picker |
| `z` | Zoom focused pane to full screen / restore split layout |
| `j` / `k`, `↓` / `↑` | Move selection down / up |
| `G` | Jump to last row |
| `g` | Jump to first row (except in Watch and Holdings, where `g` opens a GTT ticket) |
| `=` | Reset all dragged pane borders to default proportions (in a workspace you made, make them even) |
| `:` | Open command palette |
| `Ctrl-K` | Open action menu |
| `T` | Open theme picker |
| `n` | Open notes pad |
| `F` | Open funds and margin breakdown modal (`j`/`k`, `PgUp`/`PgDn` or the wheel scroll it on a small terminal) |
| `H` | Hide / show account figures (privacy mode) |
| `A` | Jump to the Alerts pane and refresh alerts from Kite |
| `Ctrl-L` | Open session event log |
| `r` | Refresh focused pane (on Alerts: toggle selected alert; use `R` to refresh) |
| `?` | Open keyboard help overlay |
| `Esc` | Close top modal or step back (closes inline chart or alert history sub-panel) |
| `q`, `Ctrl-C` | Quit (`q` inserts text inside notes and search inputs; `Ctrl-C` quits from anywhere) |

### Chart

Available when a Chart pane is focused or when an inline chart is open on Orders, Holdings, or Positions:

| Key | Action |
| --- | --- |
| `c` | Open / close inline chart on Orders or Holdings |
| `Enter` | Open / close inline chart on Positions |
| `/` | On the Trading Chart pane: chart any instrument without adding it to a watchlist |
| `C` | Expand chart to fill workspace / restore split layout |
| `i` | Cycle candle interval (`1m`, `5m`, `15m`, `1h`, `1D`) |
| `v` | Toggle volume histogram |
| `I` | Cycle technical indicator (`SMA`, `EMA`, `Bollinger`, `RSI`, `MACD`, `none`) |
| `h` / `l` | Step to older / newer candle |
| Mouse move | Inspect candle under pointer |
| Mouse click | Pin inspection cursor to clicked candle |

### By pane

| Key | Pane | Action |
| --- | --- | --- |
| `[` / `]` | Overview | Focus Positions / Holdings snapshot |
| `Enter` | Overview | Open selected row in the Portfolio workspace |
| `p` / `Shift-P` | Overview (Movers) | Cycle forward or backward through presets in picker order, including Gainers + Losers. |
| `Ctrl-P` | Overview (Movers) | Search screener presets. Use ↑/↓ and Enter to select, or Esc to cancel. Choose Gainers + Losers to restore the default. |
| `u` | Overview (Movers) | Cycle movers index universe |
| `/` | Watch | Search and add an instrument |
| `d` | Watch | Remove selected instrument from watchlist (immediate, no confirmation) |
| `w` | Watch | Create or switch watchlist (opens `:wl `) |
| `[` / `]` | Watch | Previous / next watchlist |
| `J` / `K` | Watch | Move selected row down / up within its group |
| `a` | Watch, Positions | Open price-alert form for selected row |
| `a` | Option Chain | Open price-alert form for focused option leg |
| `B` | Holdings | Open price-alert form for selected holding |
| `a` | Holdings | Open CDSL TPIN/OTP authorisation (for accounts requiring consent) |
| `a` | Alerts | Pick an instrument, then open the price-alert form |
| `a` / `e` / `d` / `c` | Alert form (basket focused) | Add / edit / remove / duplicate a basket order |
| `[` / `]` | Alert form (basket focused) | Move selected basket order earlier / later |
| `b` / `s` | Watch, Positions, Holdings, Chain | Open Buy / Sell order ticket (Chain: focused leg) |
| `g` | Watch, Holdings | Open GTT ticket |
| `x` | Positions | Open a ticket that exits the selected position |
| `c` | Positions | Open product conversion form |
| `u` | Positions | Cycle grouping: off, underlying, underlying and expiry |
| `U` | Positions | Collapse / expand all groups |
| `u` | Holdings | Show only MTF holdings, or all |
| `S` | Positions, Orders, Holdings, MF, GTT, Alerts | Cycle sort column (`▲`/`▼` indicator; clicking a column header also sorts) |
| `Space` / `Ctrl-A` | Orders | Mark selected open order / mark all open orders |
| `x` | Orders | Cancel marked orders or selected open order (with confirmation) |
| `Space` / `Ctrl-A` | GTT | Mark selected trigger / mark all triggers |
| `x` | GTT | Delete marked triggers or selected trigger (with confirmation) |
| `m` | Orders, GTT | Modify selected open order or active GTT trigger |
| `Enter` | Orders | View order detail and status history |
| `Enter` / `z` | Trading (Depth) | Expand 5-level depth ladder with full quote and range block |
| `Enter` | Alerts | Toggle trigger history panel for selected alert |
| `PgUp` / `PgDn` | Alerts | Scroll the trigger history panel |
| `e` | Alerts | Edit selected alert |
| `Space` / `Ctrl-A` | Alerts | Mark selected alert / mark all alerts |
| `d` | Alerts | Delete marked alerts or selected alert from account (with confirmation) |
| `r` / `R` | Alerts | Enable or disable selected alert (confirming first when enabling an ATO) / refresh alerts |
| `u` | Option Chain | Cycle built-in index underlying |
| `/` | Option Chain | Search for a stock or index underlying |
| `[` / `]` | Option Chain | Previous / next expiry |
| `h` / `l` | Option Chain | Focus Call (`CE`) / Put (`PE`) side |
| `o` | Option Chain | Show open interest in lots / quantity |
| `S` | Option Chain | Reverse the strike order |
| `c` | Option Chain | Go to the selected contract's chart; press again to return to the chain |
| `[` / `]` | Bids | Previous / next section |
| `a` | Bids (IPO) | Toggle between IPO issues and your applications |
| `Enter` | Bids | Open upcoming IPO details if available, otherwise open the active section on Kite Web |
| `s` | Bids (Auctions) | Open sell order ticket for selected auction holding |

---

## Settings: tui.json

The TUI reads `~/.config/kite/tui.json` (on macOS, `~/Library/Application Support/kite/tui.json`) once at startup. Every field is optional; omitted fields or unrecognised enum values (such as an unknown preset theme name) fall back to that field's default.

> [!WARNING]
> If `tui.json` contains malformed JSON or a field has the wrong JSON type (for example, `"chart_volume": "invalid"` instead of a boolean), the TUI ignores the entire file and uses built-in defaults for all settings. Only `privacy` is still read when another field has the wrong type. Manual edits take effect on the next launch. Use `Ctrl-K` → **Show settings file path** to check the active path.

The TUI immediately saves changes to `tui.json` for the theme (`T`), chart indicator (`I`), Movers preset and universe, position grouping (`u` on Positions), open interest in lots (`o` on Option Chain), strike order (`S` on Option Chain), privacy mode (`H`), pane split ratios, active workspace and focused panes, and the open watchlist per user ID. Saving updates only the modified keys while preserving any custom fields you added, formatting the file with sorted object keys. UTF-8 BOMs are accepted, and if duplicate keys exist in a hand-edited file, the last key wins.

```json
{
  "theme": "dracula",
  "default_product": "MIS",
  "chart_interval": "5m",
  "chart_volume": true,
  "option_oi_lots": true,
  "option_strikes_descending": true,
  "chart_indicator": "ema",
  "movers_preset": "quality_compounders",
  "movers_universe": "nifty500",
  "positions_grouping": "underlying",
  "splits": { "trading_root": 0.45 },
  "poll_secs": {
    "orders": 5,
    "positions": 5,
    "holdings": 30,
    "margins": 30,
    "gtt": 60,
    "alerts": 60
  }
}
```

| Field | Supported values & behaviour |
| --- | --- |
| `theme` | Preset theme name or custom theme object (see [Themes](#themes)). |
| `default_product` | `CNC`, `MIS`, `NRML`, or `MTF`. Overrides the order ticket's initial product selection until you send an order in that segment. |
| `remember_fno_quantity` | Boolean (`false` by default when omitted). When `true`, a new `NFO` or `BFO` ticket starts with the quantity you last sent for the same underlying. It is kept until you quit. Tickets opened from an open position or from Holdings neither use nor change it. |
| `option_oi_lots` | Boolean (`false` by default when omitted). Whether the option chain shows open interest in lots. Updated automatically when you press `o` on the chain. |
| `option_strikes_descending` | Boolean (`false` by default when omitted). Whether the option chain puts the highest strike on top. Updated automatically when you press `S` on the chain. |
| `privacy` | Boolean (`false` by default when omitted). Whether the TUI hides account figures. Updated automatically when you press `H`. |
| `chart_interval` | Initial chart interval at startup: `1m`, `5m`, `15m`, `1h` (also accepts `60m` or `hour`), or `1d`. |
| `chart_volume` | Boolean (`true` by default when omitted). Controls whether charts open with the volume subplot visible. Pressing `v` toggles volume for the current session only. |
| `chart_indicator` | `none`, `sma`, `ema`, `bollinger` (or `bb`), `rsi`, `macd`. Updated automatically when you press `I`. Unrecognised values default to `none`. |
| `movers_preset` | Saved screener preset key, or `null` for Gainers + Losers. Changing the preset keeps the current universe. If Kite removes the saved preset, the pane says so and goes back to Gainers + Losers. |
| `movers_universe` | `nifty50`, `nifty100`, `nifty500`, `nifty_fno`, or `all`. Pressing `u` saves the selection. On startup, `all`, missing or unrecognised values fall back to `nifty50`. |
| `positions_grouping` | `none` (the default), `underlying`, or `underlying_expiry`. Updated automatically when you press `u` on Positions. |
| `splits` | Object mapping split keys to the fractional width/height (`0.0`–`1.0`) occupied by the first pane. Saved when a border drag ends; cleared by pressing `=`. |
| `workspaces` | Per-user map tracking the active workspace, focused pane, and zoomed state. Managed automatically by the TUI. |
| `custom_workspaces` | The workspaces you made, by number key (`7`, `8`, `9`), each with a `name` and a `layout`. Shared by every user ID. Managed automatically by the TUI, which does not overwrite a workspace that another window has changed: restart it to load the change. |
| `selected_watch` | Per-user map tracking the last open watchlist ID. Managed automatically by the TUI. |
| `poll_secs` | Background refresh intervals in seconds (clamped to `2`–`600`) for `orders`, `positions`, `holdings`, `margins`, `gtt`, and `alerts`. Mutual fund holdings share the `holdings` interval. |
| `update_check` | Boolean (`true` by default when omitted). Set `false` to stop the TUI from checking GitHub for a newer release. See [Update notice](#update-notice). |

- **`splits` keys:** `chart_right`, `chart_bottom`, `overview_main`, `overview_books`, `trading_root`, `trading_right`, `trading_bottom`, `portfolio_root`, `portfolio_left`, `portfolio_right`, `derivatives_root`, `derivatives_right`, `orders_root`, `orders_right` (legacy `watch_detail` is ignored).
- **`workspaces` schema migration:** Written with a `version` field. The TUI transparently migrates `version: 1` state (from before multi-pane workspaces) to the corresponding modern workspaces and preserves unknown future versions untouched.

### Themes

`theme` accepts either a built-in preset name or a custom palette object. Built-in presets (in picker order):

`kite`, `ayu`, `catppuccin`, `catppuccin-frappe`, `catppuccin-macchiato`, `cobalt2`, `dracula`, `everforest`, `github-dark`, `gruvbox`, `kanagawa`, `material`, `matrix`, `monokai`, `nightowl`, `nord`, `one-dark`, `rose-pine`, `solarized`, `solarized-light`, `system`, `tokyo-night`.

- **Flexible matching:** Preset names ignore surrounding whitespace, letter case, and `-`/`_` separators (`tokyonight` and `tokyo_night` both match `tokyo-night`).
- **Default selection:** `kite` is the default on truecolour terminals. On Apple Terminal (when truecolour is not advertised) and when `TERM=dumb`, the default falls back to `system` unless an explicit `theme` is configured in `tui.json`.
- **`system` theme:** Inherits your terminal emulator's native background, foreground, and ANSI palette without overriding background or border fills. Note that the TUI does not read `NO_COLOR`.
- **Interactive switching:** Press `T`, select **Switch theme…** in `Ctrl-K`, or run `:theme NAME`. Typing in the theme picker filters the list and previews each theme live as you move the highlight. Press `Enter` to save or `Esc` to revert.
- **Preserving custom themes:** If you have a custom theme object in `tui.json` and switch to a built-in preset using the picker, the TUI backs up your custom object under `"saved_custom_theme"` in `tui.json` so you can copy it back to `"theme"` at any time.

A custom theme object can specify any subset of the keys below using standard 16-colour ANSI names (case-insensitive) or `#RRGGBB` hex strings. Omitted or invalid keys fall back to terminal defaults (the legacy three-key `{ "accent", "up", "down" }` format continues to work):

```json
{
  "theme": {
    "background": "#1e1e2e",
    "surface": "#313244",
    "text": "#cdd6f4",
    "text_muted": "#b6b8c2",
    "border": "#45475a",
    "selection": "#45475a",
    "accent": "#cda9f7",
    "up": "green",
    "down": "#ff9f9f",
    "warning": "#f9e2af",
    "error": "#f5a0b8",
    "info": "#92bafa"
  }
}
```

| Key | UI elements coloured |
| --- | --- |
| `background` | Main terminal background (omit to keep your terminal's native background) |
| `surface` | Modal and floating panel backgrounds |
| `text` | Primary body text (omit to keep your terminal's default foreground) |
| `text_muted` | Labels, key hints, dividers, and table column headers |
| `border` | Inactive pane and table borders |
| `selection` | Selected table row background (omit to use reversed terminal colours) |
| `accent` | The `kite` header mark, active tab, focused pane/modal borders, and input prompts |
| `up` | Gains, buy tags, bids, live connection indicator, and success messages |
| `down` | Losses, sell tags, asks, and offline/expired status indicators |
| `warning` | GTT and confirmation borders, pending states, pre-open phase, and reconnecting indicator |
| `error` | Error toasts, form validation errors, and failed lookups |
| `info` | Informational messages |

#### Contrast

In every built-in preset except `system`, every foreground text token (`text`, `text_muted`, `accent`, `up`, `down`, `warning`, `error`, `info`) is verified to maintain a contrast ratio of at least **4.5:1** ([WCAG 2.2 AA minimum for normal text](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html)) against that preset's `background`, `surface`, and `selection` fills:

- **`selection` contrast:** Selected table rows preserve per-cell semantic colours (gains remain green and losses remain red on the highlighted row), so foreground tokens are contrast-checked against `selection` as well.
- **Tuned editor palettes:** Presets inspired by popular editor themes preserve their signature background and border hues while adjusting foreground lightness where needed to meet the 4.5:1 threshold.
- **Solid badges:** Text rendered atop solid accent or status fills (the active workspace tab, active selector pills, and the notes cursor) automatically picks black or white for maximum legibility.
- **Non-colour cues:** Row selection never relies on colour alone—the selected row is marked with a `▶ ` prefix and bold text, and active Bids section tabs are underlined.
- **Custom and `system` palettes:** Custom theme objects are applied verbatim without automatic contrast modification.

---

## Safety

**Actions that always require explicit review and confirmation:**

The following actions open a confirmation modal showing the exact parameters or changes before anything is transmitted. The modal footer states whether you are confirming a live Kite API request, a local change, or a session logout:

- Placing, modifying, or cancelling (`x`) an order (including auction sell orders)
- Creating, modifying, or deleting (`x`) a GTT trigger
- Converting a position's product (`c` on Positions)
- Saving an Alert-to-Order (`ATO`) alert, enabling a disabled `ATO` alert (`r` on Alerts), or deleting any alert (`d` on Alerts)
- Deleting a watchlist (`:wl delete`)
- Starting CDSL TPIN/OTP authorisation (`a` on Holdings), logging out, or deleting a local note (`d` in Notes)

**Actions sent immediately without a confirmation modal:**

- Toggling a **Simple** alert between enabled and disabled, or disabling an **ATO** alert (`r` on the Alerts pane)
- Saving a **Simple** (notify-only) alert (`Enter` in the alert form)
- Watchlist edits: adding (`/`), removing (`d`), reordering (`J`/`K`), creating (`:wl NAME`), or renaming (`:wl rename NAME`) a watchlist

**Connection, session, and timeout safeguards:**

- **Expired authentication:** If Kite rejects your access token, the header shows `○ auth expired`, trading shortcuts display ``auth expired, run `kite auth login` ``, and the active session terminates cleanly back to the sign-in screen. While an order request is in flight, trading keys wait for it to finish before initiating another order action.
- **Network drops:** On transient network failures, the TUI keeps the last known data on screen, displays an error toast, and retries automatically. The WebSocket ticker reconnects with exponential backoff up to 30 seconds. Until it is back, positions and holdings show the prices from their latest refresh. Empty panes explain why data is unavailable and show the key to retry.
- **Credential privacy:** The TUI never displays passwords or access tokens on screen or in logs.
- **Unknown write outcomes:** Kite may have applied an order, GTT, conversion, alert or watchlist change that times out, loses its connection, or gets a 5xx or unreadable response. The TUI says that the outcome is unknown and **never sends the change again**. Check the affected book before you retry.

---

## Files the TUI writes

| File | Contents |
| --- | --- |
| `~/.config/kite/tui.json` | Theme, preferences, pane border splits, poll intervals, workspace focus, and open watchlist per user ID |
| `~/.config/kite/notes.json` | Local trading notes and scratchpad entries |
| `~/.config/kite/config.json` | Saved session credentials written by the sign-in screen (see [Configuration](configuration.md)) |
| `~/.cache/kite/instruments.json`, `instruments.bin` | Cached exchange instrument master, and a faster copy built from it |
| `~/.cache/kite/update.json` | Latest release seen and when it was checked (see [Update notice](#update-notice)) |

Every file save writes to a temporary file in the same directory and atomically renames it into place, ensuring an interrupted write never leaves a corrupted or truncated file. `notes.json` is only rewritten when note contents actually change. Symlinked configuration, settings, and notes files are respected (writes replace the resolved target file, while broken symlinks report an error).

### Running more than one window

You can run several TUI instances at once in separate terminals or tmux panes. They share one signed-in session but nothing else:

- **Local state:** Instances do not synchronise `tui.json` or `notes.json`. The last instance to save wins, and concurrent note edits do not merge. A `kite tui --token` session never writes to `notes.json`.
- **Live data:** Each instance opens its own WebSocket ticker connection. Kite caps concurrent ticker connections (see [rate limits](troubleshooting.md)), so an instance beyond that cap may get no live ticks. Press `Ctrl-L` in that window to see the ticker error.
- **Polling:** Each instance polls orders, positions, holdings, funds, GTTs and alerts on its own timer, and loads its own chart candles. With default intervals this is far below Kite's REST limits, but opening charts in several windows at once can briefly hit the historical-candle limit (`HTTP 429`). Raise `poll_secs` in `tui.json` if you run many instances.

### Update notice

At startup the TUI checks GitHub for a newer `kite` release in the background. It never delays startup or sign-in, and it never upgrades on its own.

- **What you see:** When a newer release exists, the header status strip shows `update vX.Y.Z` in the warning colour, and a toast names the command to run. The toast appears once per release; later sessions show only the header item. The header item has the lowest priority in the status strip, so a narrow terminal hides it before the other fields.
- **How to upgrade:** Quit the TUI and run `kite upgrade`. When `kite upgrade` would refuse to replace the binary (a Nix store path, a symlink placed by a package manager such as Homebrew, or a directory you cannot write to), the toast says to upgrade with your package manager instead.
- **How often:** At most once a day. The result is cached in `~/.cache/kite/update.json`, so windows opened later that day reuse it; windows started at the same moment may each look it up. When a lookup fails, the TUI keeps showing a newer release it already knows about and retries at the next launch. If the cache cannot be written, the header item still appears but the toast does not, so it cannot repeat on every launch.
- **What it sends:** One unauthenticated request to `github.com/zerodha/kite-cli/releases/latest`, the same lookup `kite upgrade --check` makes. No user ID or session data is sent.
- **Turning it off:** Set `"update_check": false` in `tui.json` or `KITE_NO_UPDATE_CHECK=1` in the environment. `kite upgrade --check` and `kite doctor` still check on demand.

---

## Connection diagnostics

Press `Ctrl-L` inside the TUI to inspect the current session's event log (no debug log is written to disk). To test your REST session and WebSocket ticker independently from the shell, run:

```bash
kite user profile
kite stream ticks --token 256265 --limit 1 --timeout-seconds 10
```

`kite user profile` verifies the signed-in REST session (there is no `auth whoami` subcommand).

A WebSocket ticker handshake rejection does not necessarily mean your REST session has expired. The ticker error includes the server's sanitised rejection reason—for example, `Invalid auth token.` can indicate that a custom ticker endpoint does not accept the configured authentication mode. Check your endpoint and authentication settings (or run `kite doctor`) before signing in again.

---

## What the TUI does not do

- **Multi-leg options strategy builder:** The Option Chain workspace provides a live option chain ladder and single-leg order ticket, not payoff graphs or multi-leg strategy execution.
- **Mutual fund order placement or SIP creation:** The Portfolio workspace's MF pane is read-only (use [`kite mf`](mutual-funds.md) CLI commands to inspect orders, SIPs, and fund lists).
- **Multi-account switching:** Switching to a different Kite user ID requires logging out and signing back in.
- **Custom columns, keybindings, or indicator periods:** Table columns, keyboard shortcuts, and technical indicator lookback periods are fixed.
- **OS desktop notifications:** Kite dispatches push/email alerts from its servers; the TUI adds an in-app message and terminal bell while open.
- **Job control suspension (`Ctrl-Z`):** The TUI does not suspend on `Ctrl-Z`, and modifier combinations (`Alt`/`Ctrl` + letter) do not trigger single-letter pane shortcuts.

[Back to the guide](README.md)
