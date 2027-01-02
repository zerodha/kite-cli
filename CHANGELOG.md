# Changelog

All notable changes to this project are documented in this file.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Changed

- `kite market resolve` finds only the instrument with the whole symbol you give, as `--exact` did. `NFO:NIFTY26DECFUT` also found the FINNIFTY, BANKNIFTY and MIDCPNIFTY futures. To find instruments by part of a symbol, use `kite market search`. `--exact` is still accepted.

### Fixed

- The Trading chart of the TUI follows Watch again when you click or pick the row that is already selected, or switch watchlists. After `/` on the chart it kept the searched instrument until the cursor moved to another row, while Depth showed the selected one.
- **Search instrument…** in the `Ctrl-K` menu of the TUI shows the instrument you pick in Trading, as typing its name in `Ctrl-K` does. From another pane it added the instrument to the watchlist and stayed there.
- A click in the empty space below the last strike of the TUI option chain only focuses the pane. It picked the last strike, and the call or the put of the side you clicked.
- `/` on the TUI option chain, and `kite options chain`, take an index by its own name, such as `NIFTY 50` or `NIFTY BANK`. They said it had no options, as its contracts are named `NIFTY` and `BANKNIFTY`.
- Enabling an ATO alert is refused when its condition is already true, as its orders would go out at once. `kite alerts enable --confirm` reads the current price first, as `kite alerts create` does, and `r` in the TUI uses the live price when there is one.
- An ATO alert, and the TUI alert form, accept a level of 0 for a quantity, such as `TotalBuyQuantity == 0`. They asked for a positive level.
- The check for a condition that is already true counts a day or intraday change that equals the level. A rise from 100 to 100.60 was taken as just below 0.6%.
- `kite alerts create`, `modify` and `enable` refuse an ATO alert as one that cannot be checked when Kite sends 0 for a value it does not have. An alert on the volume of an index was sent, and the day change of a share with no previous close was its whole price.
- The TUI option chain scrolls only when the selection reaches the top or bottom row, as the other tables do. It put the selected strike back in the middle every time, so the rows moved under the mouse on each click.
- `kite watchlist remove` finds an instrument by every name that `kite watchlist add` knows it by, such as `INDICES:NIFTY 50`, and finds a row for which Kite sent no exchange. It said they were not on the watchlist.
- `kite market quote`, `ohlc` and `ltp` take a symbol in any case, as other commands do. For `nse:infy` they said that Kite returned no quote.

## [0.3.5] - 2026-12-31

### Added

- `kite.exe` is signed by Zerodha Broking Limited, so Windows can tell who published it. Smart App Control blocked the unsigned one.
- `kite market resolve --exact` finds only the instrument with that whole symbol. `NFO:NIFTY26DECFUT` also found the FINNIFTY, BANKNIFTY and MIDCPNIFTY futures.
- The tables of `kite market resolve`, `search` and `instruments` have a `FREEZE` column with the freeze quantity. Only `--json` had it.

### Fixed

- The MF pane of the TUI counts pledged units. It showed only the units that were not pledged, so the quantity, invested amount, value and P&L of a pledged fund, and the totals, were too low.
- `kite doctor` says where your own API key is set: `KITE_API_KEY` or `config.json`. It said only `set`, so a key left there for another app went unnoticed. `--json` has it as `auth.api_key_source`.

## [0.3.4] - 2026-12-30

Version 0.3.3 was tagged but never published, so its changes are listed here too.

### Added

- The TUI alert form has a `Name` field, for new and saved alerts, with or without orders. A new alert starts with the symbol as its name, and the review of an alert that places orders shows the name. Every alert made in the TUI was named after its symbol, and only `kite alerts modify --name` could change that.
- Install `kite` on macOS and Linux with Homebrew: `brew install zerodha/tap/kite`.
- `kite alerts create` and `kite alerts modify` take orders with `--order` or `--orders-file`, for an alert that places them when it triggers (ATO). The dry run shows the condition and every order. A confirmed write is refused when the condition is already true. Only the TUI could do this.

### Changed

- The Linux and macOS installer puts `kite` in your home directory, `~/.local/bin` unless `~/.cargo/bin` is already on your `PATH`. It no longer picks `/usr/local/bin` when that is writable, except for root. It prints the command that adds the directory to your `PATH`, and says when an older `kite` elsewhere would run instead.

### Fixed

- `Esc`, `Ctrl-C` and a stop signal cancel the TUI sign-in while it waits for Kite. They did nothing until the request ended or timed out.
- `kite auth login` sends the password as typed. It dropped spaces at the start and the end, so such a password was refused.
- The number fields of the TUI order ticket and of the GTT, alert, basket order and position conversion forms have a cursor: `←`, `→`, `Home`, `End` and `Delete` work, and typing goes in at the cursor. Only `Backspace` at the end worked, so a wrong first digit meant typing the whole number again. The hints name what the arrow keys do in the field you are in.
- Notes saved in one TUI window stay when another window saves, and the second window then shows them too. A note changed in both is kept in both versions. The last window to save wrote its own list over the file, so new notes were lost and deleted ones came back.
- Each folio of a mutual fund can be selected in the TUI. With two folios of one scheme, the cursor went back to the first. The same goes for two corporate actions of one company in Bids.
- On IPO & Bids in the TUI, the applications table has a highlighted row only when it has the focus. It followed the cursor of the IPO table above it, so two rows looked selected.
- `kite` uses the last saved instrument list, up to a week old, when today's cannot be downloaded, and says so. Search, alerts, streams and the option chain failed, though a usable list was on disk. The TUI uses it too until the download works.
- `kite alerts create` and `kite alerts modify` accept `INDICES:NIFTY 50`, the name `kite alerts list` shows. So do `kite watchlist add` and `kite stream ticks`.
- `kite stream ticks` says what ends the stream. With `--limit 0` it said "runs until interrupted" and stopped after 30 seconds.
- The put-call ratio of `kite options chain` counts strikes that list only a call or only a put. One such strike left it empty.
- `kite orders place` and `kite orders modify` refuse a value the order type does not use: a trigger price or market protection on a `LIMIT` order, or a price on a `MARKET` order. Kite ignores it, so a `LIMIT` order meant as a stop went out as a plain one.
- `j`/`k`, the arrow keys, `g`/`G` and `Home`/`End` scroll a TUI review or confirmation that is taller than the terminal, and the popup names the keys. Only `PgUp`, `PgDn` and the mouse wheel did.
- `PgUp`/`PgDn` and the mouse wheel scroll the text of the selected note in the TUI, and `g`/`G` and `Home`/`End` go to the first and last note. A long note was cut off after two lines. The event log takes `Home`, `End` and the wheel over its message too.
- `PgUp`/`PgDn` and the mouse wheel scroll the trigger history of a TUI alert. It showed the first three triggers at most, whatever number its title gave.
- `j`/`k`, the arrow keys, `g`/`G` and the mouse wheel scroll the TUI Movers pane, and its header stays in view. In a short pane the last rows could not be reached.
- When Kite refuses a sign-in because of its API key, `kite` says where the key was set: `KITE_API_KEY` or `config.json`. A key left there for another app looked like a problem with the sign-in.
- Instrument search, the command palette and the theme filter in the TUI have a cursor: `←`, `→`, `Home`, `End` and `Delete` work, and typing goes in at the cursor. Only `Backspace` at the end worked. `Delete` works in the note editor too.
- The fields of the TUI sign-in screen have the same cursor, so you can correct a user ID, password or code in the middle.
- A long text in the TUI instrument search or command palette scrolls sideways, so the cursor stays in view. It ran out of the box.
- Hindi, flags and some emoji typed or pasted into the middle of a TUI note stay in order. Parts of them went in after the next character.
- `j`/`k`, the arrow keys, `g`/`G` and the mouse wheel scroll the TUI Indices and Funds panes. On a small terminal the last rows could not be reached: the wheel scrolled only Funds, and the keys neither, though the hints named them.
- The TUI funds and order detail popups scroll when they are taller than the terminal, and order detail shows the whole history of an order. It showed the last six steps.
- `buy SYMBOL` and `sell SYMBOL` in the TUI command palette no longer add the instrument to your Kite watchlist. They added it as soon as the ticket opened, and it stayed there when you cancelled.
- A TUI ticket gets the live price of its instrument as soon as it opens, also when no pane shows that instrument.
- A cover order sent from the TUI no longer changes what the next ticket starts with. That ticket started with `MIS`, `DAY` and autoslice off, so a delivery order could go out as intraday.
- A number pasted into a TUI ticket or form replaces what is in the field. It went after it, so `10` pasted over the suggested quantity `1` became `110`, and `1520.50` was refused after a suggested price.
- The installer picks the native build on Apple Silicon when the terminal runs under Rosetta. It picked the Intel build, and `kite upgrade` kept it. Run the installer again to switch at once.
- TUI charts and price trails follow a trading session held on a Saturday or a Sunday, such as the Budget day session of 1 February 2026.

## [0.3.2] - 2026-12-29

### Added

- Reverse the strike order of the TUI option chain with `S`, to put the highest strike on top. The choice is saved in `tui.json`.
- The TUI shows the name of a watchlist group in the colour you gave it on Kite Web.

### Changed

- The TUI option chain shows the call and put prices right beside the strike. `CHG%` was between them.
- The TUI asks again before it places an order as AMO. When Kite takes a regular order only as an after-market order, the review opens once more with the variety `AMO`, and nothing is sent until you confirm it. It sent the AMO at once, though it can fill at a very different price in the next session.

### Fixed

- The TUI option chain keeps the strike you pick. The next price of the underlying could move the selection to the ATM strike once, just before you pressed `b` or `s`.
- A key that arrives just after the TUI's session ends, such as `y` on an open review, no longer sends the order with the old session.
- The TUI's message about a failed order, GTT, alert, conversion or watchlist change stays until you close the window that covers it. It could go away unseen.
- The Indices panel on the TUI's Overview says how to add an index when the watchlist has none: press `Ctrl-K`, type its name and press `Enter`. It said only to add one, even while the watchlist was loading or had failed to load. `r` on the panel now reloads the watchlist too.
- `kite mf search` and `kite mf instruments` show the error when Kite answers with one instead of the fund list. `search` said `No results.`, and `instruments --out` saved the error as the CSV file, both with exit code 0.
- The TUI shows live prices for indices, the watchlist, the option chain and GTTs in an account with more than about 3,000 holdings. The holdings took up every instrument that Kite streams on one connection, so the Indices panel stayed at `waiting for index quotes…`. Holdings that do not fit show the price from the last refresh.

## [0.3.1] - 2026-12-28

### Added

- Hide your account figures in the TUI while you share the screen. `H` masks funds, quantities, average prices, values and P&L in every pane, and shows them again. Order tickets and reviews still show what you are about to send.
- `kite orders modify` and `kite orders cancel` take `--parent-order-id`, for the second leg of a cover order. The TUI already sent it.

### Fixed

- The TUI shows the prices and P&L that Kite returns for positions, holdings and auctions while the ticker reconnects. It kept the last tick from before the drop, so a loss could show as a profit, even after `r`.
- The day return in the TUI's Overview, Holdings and MF totals is right when Kite sends no previous close for a holding. The holding's day P&L was counted without its previous value, so the percentage came out too high.
- The dry run of `kite request post` and `kite request put` shows every value of a repeated `--form` field, in the order they are sent. It showed only the last one, while `--confirm` sent them all. With `--json`, `body.form` is then a list of `[key, value]` pairs, like `query`; other dry runs keep their object.
- Holding `Enter` on a TUI ticket no longer runs through the review and sends the order at the usual key repeat rates. Most terminals send a held key as separate presses, and the second one confirmed the review. The same goes for `y`, and for every other review. If you press the same key again within 2 seconds, it now counts a quarter of a second later, once it is clear that the key is not held. A second press within a quarter of a second does not count.
- A TUI ticket that closes a position, or sells a holding or an auction holding, goes back for a check when the quantity you hold changes before you send it. An exit for 10 could still be sent after the position had closed, and open a new one the other way. The same goes for pledged shares.
- Modifying a partly filled order in the TUI shows how much has filled and how much is left, and refuses a quantity that leaves nothing to fill. If the order's quantity, type or price changes elsewhere first, the ticket goes back for a check instead of undoing that change.
- Modifying a GTT or an alert in the TUI no longer undoes a change made elsewhere while the form or its review is open. A GTT ticket goes back for a check and names the new trigger and limit. An alert form asks you to open the alert again, so one that has just fired is not enabled by accident.
- The TUI refreshes orders and positions after the last order update in a burst. An update within 2 seconds of the previous refresh was not followed by another. A sale from Holdings refreshes that pane too, and an answer that arrives late no longer replaces a newer one.
- The TUI no longer turns a saved GTT that places a `MARKET` order into a `LIMIT` one when you modify it. It asks you to edit that GTT on Kite Web.
- The TUI asks you to edit a trailing `BUY` GTT on Kite Web, as its ticket trails only `SELL` triggers. `Enter` in that ticket did nothing, and changing the side and back saved the GTT without its trailing distance. The same goes for any GTT that the ticket cannot hold whole, such as one that watches one instrument and places an order for another. A trailing distance on a contract with a tick below ₹0.01 is no longer rounded to two decimals.
- Orders that Kite does not take are refused before the review in the TUI, and by `kite orders place`: an iceberg order that is not `LIMIT` or `SL`, and `TTL` validity on BFO or MCX. `kite orders place` also refuses a disclosed quantity below the exchange's minimum, 10% of the order on NSE, BSE, CDS and BCD and 25% on MCX.
- `kite orders place` checks the exchange and the size of an iceberg order, as the TUI does: at least ₹1 lakh on NSE and BSE, or 5 lots of an F&O contract when you leave out `--iceberg-quantity`.
- The TUI checks the ₹1 lakh minimum of an equity iceberg order before the first price arrives. It let a smaller order through to the review.
- Pasting text that is not a valid number into a TUI number field no longer enters a different number. Pasting `10.00` into Quantity entered 1000; now the field stays as it was and a message says why.
- `Down` on Price and Trigger of an order in a TUI alert's basket stops at `0.00`, as in the order ticket. It went on to `-0.05` and below.
- Choosing `OCO` in a TUI GTT ticket keeps the trigger, limit and quantity you had, as the target or the stop loss, whichever side of the last price the trigger is on. Only the other leg is suggested, and going back to `single` brings back the leg you started with. A saved target was replaced by a suggested stop loss that kept the target's limit.
- Going to `co` and back in the Variety field of a TUI ticket brings back the product, order type, trigger, validity and Autoslice you had. A `CNC` stop-loss sell came back as an `MIS` `LIMIT` order.
- The TUI refuses an OCO whose stop loss and target are both above or both below the last price. It could review one with a saved target as its stop loss, if you chose `OCO` before the first price arrived.
- A `BUY` OCO GTT on NSE or BSE is refused before the review in the TUI, and in `kite gtt place` and `kite gtt modify`. Kite takes a `BUY` OCO only for F&O contracts.
- The cursor in a TUI watchlist stays where you moved it after you reorder a row or add one. It jumped back to that row when the list was saved, so `d` could remove the wrong instrument.
- `kite watchlist add` puts the instrument in the first group when that group is empty. It used the first group that had an instrument.
- A new contract can be added to a watchlist that still holds the expired contract whose token it got, in `kite watchlist add` and in the TUI. Kite reuses these tokens, and the new contract was taken for the old one.
- Enabling an ATO alert in the TUI shows every order in full, and which instrument the condition watches. An order that the TUI cannot edit, such as an `MTF` one, showed only `Kept as saved`, and a long contract name was cut before its strike. If the alert changes on Kite while the confirmation is open, the TUI shows it again. It refuses to enable one with no orders, or with an order whose details Kite left out.
- The dry run of `kite alerts enable` shows the condition of an ATO alert and every order that enabling it arms, also with `--json`. It showed only the new status. As in the TUI, the command refuses to enable one with no orders, or with an order whose details Kite left out.
- The option chain marks an ATM strike only when it has a price for the underlying. It marked the middle strike instead, so an MCX chain could show an ATM far from the price.
- A candle you select in a TUI chart, with `h`, `l` or a click, stays selected as new candles open and after a reconnect. The selection moved to the next newer candle each time one opened.
- The circuit limits in the TUI's Depth pane follow changes that the exchange makes during the day. They are read again every 5 minutes, after a reconnect, and with `r` on Depth or the watchlist. They kept the values from when the TUI started.
- The TUI checks a new ATO alert against the live price again when you send it. If the condition became true during the review, the alert is not sent and its orders stay in the form.
- The TUI shows the P&L of your mutual funds. Kite sends a P&L of 0 for every fund, so each one, and the total, showed `+0.00`. The TUI now works it out from the units, average and NAV, as `kite mf holdings` does.
- The day P&L of a TUI holding without a previous close follows the live price. It stayed at the figure from the last refresh, so a holding that had fallen could still show a gain. Its day change percentage, and that of a fund without a previous NAV, now agrees with the total, also in `kite portfolio holdings`.
- After you change an alert, a GTT or an order in the TUI, you can change it again once its new version has loaded. A second change made before that started from the old values and could undo the first, or enable an alert that was still being disabled.
- `s` and `g` on a TUI holding with no shares left to sell say so. They opened a ticket to sell 1, also for an MTF holding you had sold in full. With only pledged shares, the ticket opens without a quantity.
- `kite market quote`, `kite market ohlc` and `kite stream ticks` show no change for an instrument without a previous close. They showed the whole price as a gain.
- The Funds pane and window in the TUI show a dash for a figure that Kite did not send, or that has not loaded. They showed `₹0.00`, so a missing live balance or commodity segment looked empty. After a failed refresh the title says `old`, with the time of the figures below it.
- An instrument list download that is stopped with `Ctrl-C`, or by a crash, no longer leaves its partial file of up to 100 MB for good. The next download removes files left more than an hour ago, and `kite market cache clear` removes them all.
- `kite upgrade` works on Windows and macOS when the binary's name is in another case, such as `Kite.exe`. It said that the installer would not replace it.
- `kite` reads JSON files that start with a UTF-8 byte order mark, as Windows PowerShell saves them with `-Encoding utf8`. The flags for GTT, margin and `kite request` files called them invalid.
- `kite portfolio positions` shows a dash for a total when Kite leaves out the P&L of a position in it. It counted that position as zero.
- Double-clicking `Review` on a TUI ticket no longer sends the order. The button that sends it could be drawn in the same place, so the second click confirmed the review. The same goes for every other review. A click within a second of another in the same place does not confirm. Nor does it press a button on a screen that the first click opened or uncovered: a double-click on `Esc:cancel` could remove an instrument from the watchlist or disable an alert.
- Moving the pointer over the TUI no longer redraws the screen when nothing changes. Each cell the pointer crossed drew a full frame; now only moves over a chart do.
- Large quantities, prices and mutual fund amounts in the TUI no longer lose their minus sign or first digits in Positions, Holdings, MF, Auctions and Overview. A short position of 10,72,125 looked long, and a fund's loss of ₹12 lakh looked like a gain. Quantities and prices are shown in full, and MF amounts that don't fit are shortened, for example `-12.00L`.
- The panel under a TUI alert makes room for basket orders that wrap in a narrow pane, and names fewer of them when the pane is short. The last order could lose its price.

## [0.3.0] - 2026-12-26

### Added

- Choose a screener preset in the TUI's Movers pane with `Ctrl-P`. Press `p` or `Shift-P` to cycle through presets. The pane remembers your selection and keeps the current index universe.
- See upcoming mainboard and SME IPOs in the TUI's IPO & Bids workspace. Select an upcoming IPO and press `Enter` to open its details on Zerodha.
- See and change your watchlists with `kite watchlist`: `list`, `show`, `create`, `rename`, `delete`, `add` and `remove`. Changes are dry runs until you pass `--confirm`.
- Build your own TUI workspaces. `:workspace new NAME` starts one from the panes on screen or from a template (Trade, Invest, Scalper, Simple, Blank), and puts it on `7`, `8` or `9`. Add, move, replace and remove its panes from `Ctrl-K`, or with `:pane right NAME`, `below`, `replace` and `remove`. Layouts are saved in `tui.json`.
- Check that a release archive was built by this repository's release workflow with `gh attestation verify`. See [Check who built a release](docs/INSTALL.md#check-who-built-a-release).
- Collapse and expand all position groups in the TUI with `U` on Positions, to see only each group's P&L and day P&L.
- See your watchlist groups in the TUI. A watchlist with more than one group shows each group's name above its instruments, as Kite web does.
- Authorise your holdings at CDSL without opening the TUI. `kite portfolio authorise` prints the link where you enter your TPIN and OTP.
- Show open interest in lots in the TUI option chain with `o`. The choice is saved in `tui.json`.
- Delete several GTTs or alerts at once in the TUI, as Kite web does. Mark rows with `Space`, or all of them with `Ctrl-A`, then press `x` on GTT or `d` on Alerts to review and delete the batch.

### Changed

- A zoomed TUI pane stays zoomed when you switch workspaces, separately for each workspace. Switching used to restore the split layout.
- Commands and TUI searches that use the instrument master are much faster. Kite CLI keeps a compact copy, `instruments.bin` (about 15 MB), next to `instruments.json` instead of parsing 100 MB of JSON each time: `kite market search` is 10 to 30 times faster.
- The daily instrument download takes about 1 second on a busy machine, where it could take 5 seconds or more.
- TUI charts draw candle bodies to an eighth of a row. Every price used to round to a whole row, so bodies looked too tall and small moves looked alike.
- A TUI chart loads as soon as you select another row. It always waited 300 ms; now it waits only while you move quickly through a list.
- Switching back to a TUI watchlist shows its rows at once, marked `refreshing…` while the current copy loads. Edits wait for that copy. Pressing `[` or `]` quickly loads the list you stop on, not every list you pass.
- `kite options chain` no longer waits a second before it shows prices. It reads spot and the contracts in one request instead of two.
- The TUI opens at once. It used to show nothing until Kite answered, for up to 15 seconds on a bad connection.
- Cancelling several orders, or deleting several GTTs, in the TUI is faster. Each request started 100 ms after the reply to the one before; now they start 110 ms apart, or when the reply comes if that is later.
- The TUI downloads a missing or stale instrument list while you sign in, so search and option chains are ready sooner. Closing the TUI during the download no longer leaves a partial file of up to about 100 MB in the cache folder.
- `kite doctor` checks your session and looks for a new release at the same time, and `kite market instruments` reads only the rows it prints.
- `kite portfolio summary` is about three times faster: it asks for holdings, positions, orders and margins at once instead of one after another. Commands that make several requests share one connection instead of opening a new one for each.
- The TUI reads circuit limits for the whole watchlist in one request, so they show as soon as you select a row. It used to ask once per row, and a row whose request failed showed no limits until the next reconnect.
- The TUI asks Kite for IPOs, applications and other bids only when the Bids pane is on screen, and only for the section you open. It used to load every section at the start of each session.
- The Windows installer finishes in about 1 second instead of 8 on Windows PowerShell, which spent most of the download redrawing its progress bar.
- Large results print faster, for example `kite --json market instruments --limit 0` to a file, a pipe or the terminal.

### Fixed

- `kite` stops with an error when Kite's server answers with a redirect. It used to follow one to any host: a password or an order could be sent again to a second server, and a redirected write was reported as submitted although nothing had accepted it. A redirected write now says that its outcome is unknown.
- The TUI shows CDS and BCD prices with four decimal places. A bid of `83.1200` and an ask of `83.1225` both used to appear as `83.12`, and a new price alert started from the rounded price.
- `market quote`, `market ohlc` and `stream ticks` show price changes on CDS and BCD with four decimal places. A move of `+0.0025` used to appear as `0.00`.
- A new order, GTT or basket order in the TUI opens only when the instrument's exact tick and lot sizes are known. Before the instrument list loaded, a ticket used a tick of 0.05, a lot of 1 and no freeze limit, and kept them after the list arrived.
- A TUI left open loads the new instrument list when it is published at 07:00 IST. It reloaded at midnight instead, so it kept the previous day's list, without that morning's new contracts, until the next midnight.
- The TUI downloads the instrument list again by itself after a failed download: after 5 seconds, 30 seconds, 2 minutes, then every 5 minutes. It did not try again until the next 07:00 IST. A form that cannot open for a contract missing from the previous day's list now says that today's list did not load, and so does a search in that list. A list requested just before 07:00 IST and saved after it no longer counts as the new day's.
- Editing a saved basket order in the TUI no longer replaces a product its exchange does not offer, such as `CNC` on NFO. The form chose another product and saved it without a message; now it does not open and says why.
- Choosing SELL before OCO in a new TUI GTT ticket now sets the stop-loss limit to its trigger price. It used to keep the suggested BUY price. A limit you entered stays unchanged.
- Editing a GTT in the TUI keeps its product. A BSE `MTF` GTT was changed to `CNC`, and an F&O `MIS` GTT to `NRML`. A GTT whose legs have different products is refused instead of changed.
- `kite gtt place` and `kite gtt modify` refuse a GTT without one trigger value and one order per leg: one of each for a single GTT, two for a two-leg GTT. The dry run had shown these as valid, even with an empty condition and no orders.
- TUI GTT tickets for BSE stocks accept `MTF`, as NSE ones do, and a new equity GTT has a Product control to choose `CNC` or `MTF`. A GTT opened from a BSE holding's MTF shares used `CNC`.
- Mouse wheel scrolling in the `Ctrl-K` command palette no longer stalls when a section header or separator line moves under the cursor.
- The `LTP` column of the TUI's GTT pane shows the live price of each active trigger, as other panes do. It showed the price saved when the trigger was set, so a trigger could look far away when it was close.
- A watchlist change is refused when Kite sends a list or instrument without an ID, and an ID with unusual characters can no longer lead the request to another Kite API route.
- `kite portfolio convert` now rejects zero and negative quantities before preparing a conversion request.
- `kite orders place` refuses a positive `--disclosed-quantity` on NFO and BFO, where Kite does not offer it. The dry run showed the order as ready to send.
- `kite orders place` and `kite orders modify` refuse a `--disclosed-quantity` larger than `--quantity` before preparing a request. The dry run showed such an order as ready to send.
- A saved instrument table (`instruments.bin`) with wrong contents is rebuilt from `instruments.json`. It could crash the command.
- Live 1h candles on NSE, BSE, NFO and BFO charts start at 09:15, 10:15 and so on, as Kite's do. They started on the hour, so the candle open when the chart loaded ended early, and every later one was 15 minutes off until the chart was loaded again.
- The volume of the current candle in a TUI chart grows as trades arrive. A candle kept the volume it was loaded with until the next one opened, all day on a daily chart, and each new candle left out the trade that opened it.
- Zooming the Overview's Indices pane shows its rows. It was empty.
- `kite historical candles` shows CDS and BCD prices to four decimals, as quotes do. It rounded them to two, so `83.1225` was shown as `83.12`.
- `kite orders place` and the TUI order ticket refuse an SL order whose trigger is past its price, higher on a BUY or lower on a SELL, before sending it. Kite rejected these, and the dry run and the review had shown them as valid.
- `kite orders modify` requires `--validity-ttl` with `--validity TTL` and refuses it without, as `kite orders place` does. The dry run used to show either as ready to send.
- The installers refuse to install when `kite` (`kite.exe` on Windows) in the install directory is itself a directory. They used to put the program inside it and report success.
- `kite auth login` no longer suggests running `kite auth login` again when Kite refuses the API key.
- The TUI header shows `F&O open` from 15:30 to 15:45 on weekdays, while NFO and BFO still trade. It showed `closed`.
- The TUI header shows `closed` on NSE and BSE trading holidays until the end of 2027. It showed `pre-open`, `open` and `F&O open`, as on any weekday.
- The TUI's Holdings and Positions panes sort a row last when it shows no value for the sorted P&L or `CHG%`. A holding marked `N/A` could be first in the default order.
- The TUI's Depth pane no longer shows old bids and asks next to a newer price when you come back to an instrument. It waits for the current ones.
- After a reconnect, every TUI chart on screen loads again. Only the option leg chart did; the others kept a gap for the time the connection was down.
- The `52wk` bar in the TUI's zoomed Depth pane covers 52 weeks. It covered about 36, so it could miss the real high or low. An instrument with a shorter history shows the weeks it covers, such as `23wk`. The `1D` chart loads 365 days instead of 250.
- `wl RENAME` in capitals in the TUI command palette offers the space before the new name, as `wl rename` does.
- Clicking `>` in a TUI form, such as the TTL minutes of an order ticket, moves to the next value. Only the space before it worked.
- The selected-alert panel in the TUI shows the `… N more` line when an alert places more than 5 orders. The line was cut off.
- Pressing `a` on Holdings in the TUI asks Kite for your account profile again if it did not load at start. It used to say that the authorisation status was still loading until you restarted.
- A TUI watchlist change that times out or loses its connection now says that its outcome is unknown and asks you to check the watchlist. It used to say `retrying automatically`, but the change was never sent again.
- A confirmed write that fails with a 5xx, such as `NetworkException` or `DataException`, or with a response that cannot be read now says its outcome is unknown, as a dropped connection already did, and `--json` marks the error with `"outcome": "unknown"`. Kite may have placed such an order, so check the order book before retrying. The TUI uses the same rule.
- `kite orders list` and `kite orders get` show `MKT` as the price of an SL-M order that has not filled, as they do for a MARKET order. They showed `0.00`.
- A failed order, GTT, alert, conversion or watchlist change in the TUI stays in the message bar until you press a key or click, for at least 5 seconds. A failed refresh could replace it at once: with no connection, `outcome unknown` gave way to `retrying automatically`, though the order is never sent again.
- Quitting the TUI no longer drops an order, cancel or other change that you confirmed a moment before. `kite` waits for Kite's answer and prints it, and sends the rest of a batch. A cancel of several orders used to stop part way with no message. The same goes for signing out, or a session that expires.
- The TUI says `order placed as AMO` when Kite takes a regular order only as an after-market order. It sent the order again as AMO, as before, but the message said `order placed`, as if it were the order you reviewed.
- Selling holdings that are not authorised at CDSL now says how to authorise them, in the CLI and the TUI. The error also shows Kite's help link as plain text instead of Markdown.

### Security

- Updated the TLS libraries. They no longer trust the compromised emSign certificate authority keys ([CVE-2026-111943](https://rustsec.org/advisories/RUSTSEC-2026-0382.html)), which could have let someone on your network read your Kite session. Other dependencies with published advisories are updated too.

## [0.2.11] - 2026-12-24

### Added

- Inspect NFO and BFO option chains with `kite options chain`, including JSON snapshots and watch mode.
- See equity totals, daily movers, available margin and open counts with `kite portfolio summary`.
- Add group membership and P&L to positions JSON with `--group-by` and `--include-groups`.
- Generate shell scripts with `kite completions`.

### Changed

- `kite orders list --status OPEN` includes orders with a cancellation pending, as the TUI does. They can still execute until the exchange confirms.

### Fixed

- The TUI option chain no longer mixes MCX and NCO contracts. Both list options such as GOLD, SILVERM, COPPER and ZINC with the same strikes and symbols, and the NCO contract replaced the MCX one, so a ticket opened from the chain could be for the wrong exchange. The chain now stays on the exchange of the contract you pick in search, opens on MCX otherwise, and names the exchange in its header.
- The TUI option chain for SILVER no longer takes its spot price and chart from the NSE ETF called `SILVER`.

## [0.2.10] - 2026-12-24

### Added

- List only MTF holdings, with their MTF quantity and average price, as Kite web's MTF filter does. Press `u` on the TUI Holdings pane, or pass `--mtf` to `kite portfolio holdings`.
- `u` on the TUI option chain also cycles to SENSEX and BANKEX.

### Fixed

- The TUI option chain shows the spot price and chart for BSE indices: SENSEX, BANKEX, SENSEX50 and FOCIT. It looked for every index on NSE.
- `kite market resolve` respects `--exchange` even for qualified symbols and applies `--limit` only to matching trading symbols.
- Iceberg orders round up the quantity per leg without overflowing for large quantities.
- `kite stream ticks` reports an error when `--timeout-seconds` exceeds the system clock's range.

## [0.2.9] - 2026-12-23

### Added

- Group positions by underlying, or by underlying and expiry, with a P&L and day's P&L total for each group. Press `u` on the TUI Positions pane, or pass `--group-by` to `kite portfolio positions`.
- The TUI option chain marks strikes where you hold an open position: `+P` for long and `-P` for short, on the call or put side of the strike.
- The Option Chain workspace charts the selected call or put below the spot chart. `c` switches between the chain and that chart, which helps on small terminals that show one pane at a time.
- The TUI Watch pane has a `TREND` column, a sparkline of the last 5 minutes of LTP received in the session. It needs a pane about 90 columns wide; press `z` to zoom.

### Changed

- The Orders pane in the TUI Trading workspace lists only open and pending orders, under the title `Open orders`. The Orders workspace still lists all of today's orders.
- Tickets opened from the TUI Option Chain start with the product you last sent for futures and options, or your `default_product`, as Watch tickets do. They always started with NRML.
- Sign-in names the 2FA methods as Kite web does, such as `Mobile App Code` instead of `app_code`, and says to open the Kite mobile app for that code. In `kite auth login` you still type the short name, which is listed next to each method.
- The focused TUI pane has the same accent border in every workspace. Positions, Holdings, MF, Orders, GTT, Alerts and Auctions only had the `>` marker.
- The TUI reviews of new and modified orders read their values from the request they send. A modify marks what it leaves alone, such as `Product  CNC (unchanged)`.
- `kite orders place` refuses cover orders that Kite would reject: an entry other than MARKET or LIMIT, a missing trigger price, or a trigger on the wrong side of the limit price. The TUI already did.

### Fixed

- Switching the side of an OCO GTT in the TUI swaps each leg's quantity along with its trigger and price. Previously only the triggers and prices swapped, so uneven leg quantities moved to the opposite leg.
- The TUI now uses the latest price when you confirm a GTT. If the price at confirmation is at a trigger or on the opposite side from the reviewed price, the ticket reopens without sending the request. After a reconnect, the TUI waits for a new price for that instrument.
- The TUI review of a GTT shows the last price and, for a single trigger, whether it fires on a rise or a fall. A trailing stop loss also shows how far the trigger trails. A trigger equal to the last price is refused before review.
- `kite orders place --variety iceberg` refuses an order with fewer lots than legs. It used to send each leg at one lot, more than the order's quantity in total.
- The TUI no longer refuses to modify an order because its own ticket does not offer that order's product.
- With `remember_fno_quantity` on, a quantity typed in the TUI command palette, such as `buy SYMBOL 130`, is remembered once sent.
- The TUI keeps large percentages whole in Watch, Positions, Holdings, MF and the Overview panels. Values such as +12,350% used to lose their sign or some digits.
- `kite upgrade` and the macOS and Linux installer refuse downloads that redirect to plain HTTP. The installer also no longer uses a predictable temporary file name.

## [0.2.8] - 2026-12-22

### Fixed

- The TUI refuses to create or modify a GTT until it has a live price for the instrument, and now subscribes to that price when the ticket opens. It used to send your limit price as the last price instead. Kite reads a single trigger's direction from the last price, so saving a GTT without changing it could turn a stop loss into a trigger that fires at once.
- Changing an open LIMIT or SL order to MARKET or SL-M sends market protection, which Kite requires. The TUI sends automatic protection, with the closing-auction choice a new order has. `kite orders modify` requires `--market-protection`, as `kite orders place` does.
- `kite orders modify` refuses a price or trigger price of 0 where the order needs one, and `--market-protection 0` outside a closing-auction MARKET change.
- Modifying a TTL order in the TUI shows the order's own minutes. It showed `TTL 1m` for any duration the ticket does not offer, such as 20 minutes.
- Overview shows `N/A` for the P&L of holdings Kite marks as discrepant, as Portfolio does.

## [0.2.7] - 2026-12-22

### Added

- `x` on the TUI Positions pane opens a ticket that exits the selected position, with the opposite side, full quantity and product filled in. It refuses closed positions and cover order positions.
- Net positions show today's P&L in a `DAY P&L` column, in the TUI and in `kite portfolio positions`.
- `"remember_fno_quantity": true` in `tui.json` starts new F&O tickets with the quantity you last sent for the same underlying. It is off by default.

### Fixed

- The TUI GTT ticket shows the product it sends. On NSE the Product row used to read `CNC (fixed)` even when it sent MTF.
- The TUI keeps the GTT product visible while you scroll the review. On short terminals, the review shows the keys for scrolling.
- TUI charts keep adding live NFO and BFO ticks to candles until 15:45, when equity derivatives close from 7 December 2026. They were taken to close with the cash market at 15:30, so since the closing auction session began on 3 August 2026 the chart stopped forming candles before F&O trading ended while the LTP kept moving.
- The TUI inline chart title says `Esc:close`. On Positions it used to say `c:close`, but `c` there opens Convert position. Chart headers no longer list `c hide`.
- `kite orders place` requires an explicit market protection choice for MARKET and SL-M orders. Use `-1` for automatic protection or `1` to `100` percent. Use `0` for an eligible regular NSE or BSE MARKET order in the closing auction.
- The TUI defaults new MARKET and SL-M tickets to automatic protection. Regular NSE and BSE MARKET tickets offer a closing-auction choice that omits protection.
- Mutual fund tables show units and minimum redemption quantities with up to three decimals and NAVs with three, matching Kite web.
- Quitting the TUI clears its last frame in terminals without an alternate screen, such as GNU screen with default settings. The shell prompt used to land on top of it.
- `b` and `s` on an open cover order position in the TUI no longer open a ticket. The ticket switched to another product, so the order would have opened a second position.
- On small terminals, the TUI's `+N hidden` count no longer covers the Positions P&L summary or the option chain's top line.
- An open position without an average price shows `N/A` for its P&L and no longer counts towards position totals, matching Kite Web.

## [0.2.6] - 2026-11-27

### Changed

- `kite alerts create` and `kite alerts modify` load the instrument list once, not twice, when both `--lhs` and `--rhs` name an instrument.

### Fixed

- TUI charts keep adding live MCX and NCO ticks to candles until 23:55 while the US is not on daylight saving time. The commodity session was taken to end at 23:30 all year, so from early November to mid-March the chart stopped forming candles for the last 25 minutes of trading while the LTP kept moving.
- Modifying an OCO GTT from the TUI keeps each leg's quantity. It used to send the stop-loss leg's quantity on both legs, so a target of 50 behind a stop loss of 100 became 100 with no warning. The OCO ticket now has an SL qty and a Tgt qty, filled from the stored legs, and the review shows each leg's quantity. The GTT list and the delete confirmation show every leg, as `kite gtt list` does ([#14](https://github.com/zerodha/kite-cli/issues/14)).
- The TUI OCO ticket puts the stop loss on the side Kite expects: below the target for a SELL, above it for a BUY. A BUY OCO used to show its target leg under Stop loss, and a new BUY OCO seeded its stop loss below the price. Switching the side of an OCO swaps its legs, and the review refuses a stop loss on the wrong side of the target.
- The TUI shows amounts and quantities that round to 100 lakh as `1.00Cr`. A figure too wide for its column, such as a Holdings P&L of +99,99,800, used to show as `+100.00L`, and volumes, OI and market depth totals from 99,99,500 to 99,99,999 showed as `100.00L`.

## [0.2.5] - 2026-11-18

### Fixed

- The TUI Movers panel says the market is closed and that movers appear after 9:15 when the market is not open. Before the open it showed a red "Market movers unavailable: bad screener payload" error and an error toast.

## [0.2.4] - 2026-11-17

### Added

- The TUI tells you when a newer `kite` release exists. The header shows `update vX.Y.Z` and a toast names the command to run, once per release. It checks GitHub in the background at most once a day and never delays startup. Turn it off with `"update_check": false` in `tui.json` or `KITE_NO_UPDATE_CHECK=1`.

### Fixed

- `kite orders place` refuses orders that are incomplete as written, in dry runs and with `--confirm`: a LIMIT or SL order without a positive `--price`, an SL or SL-M order without a positive `--trigger-price`, `--variety iceberg` without `--iceberg-legs`, `--variety auction` without `--auction-number`, `--validity TTL` without `--validity-ttl`, and iceberg or TTL flags given without their variety or validity. It previously printed a dry run and exited 0.
- `kite orders place` and `kite orders modify` refuse a zero or negative `--quantity` and a negative `--disclosed-quantity`.
- `kite orders place --variety iceberg` without `--iceberg-quantity` sends the per-leg quantity Kite web sends: the quantity split across the legs, rounded up to whole lots of the instrument. It previously sent no per-leg quantity.
- An autoslice order placed from the TUI order ticket shows an error toast when Kite rejects a slice. The toast counts the failed slices and gives each one's reason. It previously showed only the first order ID as placed. This also covers orders the ticket slices by itself above the freeze quantity.
- The TUI shows rupee totals to the paisa, as Kite does: the Positions P&L summary, the Overview tiles and panel totals, the Holdings title, Funds and the available margin in the header. They were rounded to whole rupees, so a P&L of +619.16 read +₹619.
- SSE IPO rows show Applied only when an application is live. Any order object in Kite's reply used to mark the issue applied, even after every application had failed or been cancelled.
- The IPO & Bids sections use Kite web's labels: Place bid for GSecs and corporate actions without an order, Give back or Pre-apply for open SSE issues, and order statuses in capitals.
- `kite stream ticks` always suggests `kite auth login` when Kite rejects the session. If the rejection arrived before the subscription went out, the hint was left off.
- `kite auth logout` keeps a token it could not revoke on Kite and retries it on the next logout, reporting the result. It previously discarded the token, so a second logout printed "nothing to revoke" while the session was still active on Kite.
- A running TUI returns to the sign-in screen within a few seconds of `kite auth logout`, and restarts on the new session after a login in another terminal. It previously kept using the token it started with.
- Logging out from the TUI revokes the session on Kite. It previously only removed the local token.

## [0.2.3] - 2026-11-12

### Changed

- Positions shows `CHG%`, each position's move from its average price like Kite Web's `Chg.`, instead of the instrument's day change. A short shows a price fall as negative, as Kite does. `S` sorts by it as `chg%`.
- Holdings renames its `P&L%` column to `CHG%` to match. The values are unchanged.

### Fixed

- `kite alerts modify --rhs` on a constant alert now defaults the right-hand attribute to `LastTradedPrice`, as the help says. It previously sent an empty attribute.
- `kite alerts modify` treats an empty stored right-hand exchange, symbol or attribute as missing. It previously sent the empty value.
- `kite orders place --autoslice` lists each slice's order ID, or the reason it failed, and the headline counts failed slices. It previously showed only the parent order ID, so a rejected slice went unnoticed.

## [0.2.2] - 2026-11-11

### Added

- Press `Enter` on Positions to open the selected position's chart.
- Chart any instrument without adding it to a watchlist: press `/` on the Trading chart pane, or run **Chart any instrument…** from the command palette.
- Holdings shows an invested, current, P&L and day change summary like Mutual funds.
- The order detail popup shows the exchange order ID and exchange time. Orders that never reached the exchange, such as rejected orders, show `not assigned`.
- `kite doctor` reports when a newer release is available. `--no-live` skips the check, and a failed check does not fail `doctor`.
- `kite upgrade` installs the latest release, or `--version X`, by running the official installer from that release's tag. `kite upgrade --check` only reports whether an update exists. Nix store and symlinked installs are refused; on Windows it prints the installer command to run after `kite` exits.

### Changed

- The Overview Positions panel shows each position's P&L% against its average price, signed for shorts, instead of the instrument's day change. Closed positions show no percentage.
- The Overview Total P&L tile shows the holdings P&L as a percentage of invested value.

### Fixed

- Positions counts a closed position's P&L as realised. Kite reports `realised` as `0` for positions squared off today, so the summary showed it as unrealised.
- Closed positions show their symbol and P&L greyed out.
- Prices with six or more digits are no longer cut off in the watchlist, orders, GTT, holdings and depth panes.

## [0.2.1] - 2026-10-27

### Fixed

- The Overview movers panel loads again. The screener service now accepts only form-encoded request bodies and rejected the JSON body with HTTP 415.

## [0.2.0] - 2026-10-23

### Changed

- The Kite Connect client is now the [`kiteconnect`](https://crates.io/crates/kiteconnect) 1.0 crate from [zerodha/kiteconnect-rs](https://github.com/zerodha/kiteconnect-rs), with its own release cycle.

## [0.1.0] - 2026-10-22

First public release.

### Terminal UI

- Six workspaces: Overview, Trading, Portfolio, Option Chain, Orders, and IPO & Bids. Switch with `1` to `6`, resize or maximise panes, and search instruments from the command palette.
- Live quotes, indices, 5-level market depth and top movers across Kite watchlists or custom instrument lists.
- Candlestick charts with volume, multiple intervals, and SMA, EMA, Bollinger Bands, RSI and MACD.
- Option chains with open interest, expiry selection and a chart of the underlying.
- Holdings, positions, mutual fund holdings, funds and live P&L in Portfolio.
- Orders, GTT triggers and price alerts, including alert-to-order baskets.
- IPOs, government securities, auctions and corporate actions in IPO & Bids.
- Local trading notes and 22 themes with live preview (`T`).

### CLI

- Commands for profile, margins, holdings, positions, orders, trades, quotes, historical candles, instrument search, GTTs, price alerts and mutual funds.
- `--json` on every command for scripts, with stable exit codes.
- Order, GTT and alert writes print the request as a dry run unless `--confirm` is passed.
- `kite stream ticks` for live ticks, and `kite request` for any other Kite Connect endpoint.
- `kite doctor` to check the install and session.

### Install

- Binaries for Linux and macOS (x86_64 and aarch64) and Windows (x86_64).
- Shell and PowerShell installers that verify the archive checksum.

### Agents

- Official agent skill in `skills/kite` so AI coding agents use the CLI safely.
