use super::super::{App, Modal, SegmentClass, Side, ToastLevel, segment_class};
use super::products::{
    ORDER_TYPES, PRODUCTS, allowed_gtt_products, allowed_products, clamp_product_index,
    default_product_index, validity_label,
};
use crate::tui::data::{AuctionHolding, Order};
use crate::tui::form::FormViewport;
use crate::tui::instruments::InstrumentStore;
use crate::tui::text_input::TextInput;
use crate::tui::ticket::{
    Closing, ClosingRow, GttTarget, ModifyTarget, SeenOrder, TicketField, TicketKind, TicketState,
    gtt_default_trigger_percent, gtt_seed_trigger, seed_qty, tick_price,
};
use kiteconnect::OrderType;

pub(super) fn known_order_type(order: &Order) -> OrderType {
    ORDER_TYPES
        .iter()
        .copied()
        .find(|t| t.to_string() == order.order_type)
        .unwrap_or(OrderType::Limit)
}

impl App {
    /// Ties the ticket just opened to what it closes. When there is nothing to
    /// close, the quantity of a new order would sell what the row does not have.
    pub(in crate::tui::app) fn set_ticket_closing(&mut self, closing: Closing, quantity: i64) {
        if let Some(Modal::Ticket(state)) = self.modals.last_mut() {
            if closing.side == state.side && quantity == 0 {
                state.qty = TextInput::default();
            }
            state.closing = Some(closing);
        }
    }

    pub(in crate::tui::app) fn contract_segment(&self, token: u32) -> &str {
        self.instruments
            .as_ref()
            .and_then(|store| store.by_token(token))
            .map(|inst| inst.segment.as_str())
            .unwrap_or_default()
    }

    pub(in crate::tui::app) fn seed_gtt_trigger(
        &self,
        token: u32,
        tick_size: f64,
    ) -> Option<String> {
        let ltp = self.live_ltp(token)?;
        let percent = gtt_default_trigger_percent(self.contract_segment(token));
        gtt_seed_trigger(ltp, percent, tick_size)
    }

    /// The tick an alert's level steps by. Orders need the exact one: use `order_specs`.
    pub(in crate::tui::app) fn alert_tick_size(&self, token: u32) -> f64 {
        self.known_contract_specs(token)
            .map_or(0.05, |(tick_size, ..)| tick_size)
    }

    fn known_contract_specs(&self, token: u32) -> Option<(f64, u32, Option<u32>, Option<u32>)> {
        self.instruments
            .as_ref()
            .and_then(|store| store.by_token(token))
            .map(|inst| {
                (
                    inst.tick_size,
                    inst.lot_size,
                    inst.freeze_quantity.filter(|&fz| fz > 0),
                    inst.max_order_quantity.filter(|&mx| mx > 0),
                )
            })
    }

    /// Lot sizes differ by underlying, so each keeps its own quantity.
    fn fno_quantity_key(&self, token: u32) -> Option<String> {
        if !self.remember_fno_quantity {
            return None;
        }
        let instrument = self.instruments.as_ref()?.by_token(token)?;
        (segment_class(&instrument.exchange) == SegmentClass::Fno && !instrument.name.is_empty())
            .then(|| format!("{}:{}", instrument.exchange, instrument.name))
    }

    /// Why the instrument list has no details for a contract. The state of today's load
    /// comes first: the previous day's list, still in use, lacks the contracts listed since.
    pub(in crate::tui::app) fn instrument_missing_reason(&self) -> &'static str {
        if self.instrument_reload.is_loading() {
            "the instrument list is still loading. Try again shortly"
        } else if self.instruments_error.is_some() {
            "today's instrument list did not load. Retrying; Ctrl-R retries now"
        } else {
            "the instrument list has none for this contract"
        }
    }

    /// The list to make orders from: today's, not a saved one in its place.
    pub(in crate::tui::app) fn order_instruments(&self) -> Option<&InstrumentStore> {
        self.instruments
            .as_deref()
            .filter(|_| !self.instruments_stand_in)
    }

    /// The contract's exact tick, lot and quantity limits. Without them it says why, and
    /// no order form may open.
    pub(in crate::tui::app) fn order_specs(
        &mut self,
        token: u32,
    ) -> Option<(f64, u32, Option<u32>, Option<u32>)> {
        let specs = self
            .order_instruments()
            .and_then(|_| self.known_contract_specs(token));
        if specs.is_none() {
            self.toast(
                ToastLevel::Info,
                format!(
                    "an order needs the exact tick and lot sizes, but {}",
                    self.instrument_missing_reason()
                ),
            );
        }
        specs
    }

    /// The instrument may be on no pane, so its price has to be asked for.
    fn show_ticket(&mut self, ticket: TicketState) {
        self.modals.push(Modal::Ticket(Box::new(ticket)));
        self.sync_subscriptions();
    }

    pub(in crate::tui) fn open_ticket(
        &mut self,
        side: Side,
        exchange: String,
        tradingsymbol: String,
        instrument_token: u32,
        qty: i64,
        product: Option<&str>,
    ) {
        if self.trading_disabled() {
            return;
        }
        let Some((tick_size, lot_size, freeze_qty, max_order_qty)) =
            self.order_specs(instrument_token)
        else {
            return;
        };
        let ltp = self
            .ticks
            .get(&instrument_token)
            .and_then(|tick| tick.last_price);

        // A caller with its own quantity has an open position or is selling a holding.
        let fno_quantity_key = (qty == 0)
            .then(|| self.fno_quantity_key(instrument_token))
            .flatten();
        let seeded = fno_quantity_key
            .as_ref()
            .and_then(|key| self.fno_quantities.get(key))
            .copied()
            .filter(|kept| kept % i64::from(lot_size.max(1)) == 0)
            .unwrap_or(qty);

        let prefs = self.ticket_prefs.get(&segment_class(&exchange)).copied();
        let product_idx = product
            .and_then(|p| PRODUCTS.iter().position(|candidate| *candidate == p))
            .or_else(|| prefs.map(|p| p.product))
            .unwrap_or_else(|| self.resolve_default_product(&exchange));
        let product_idx = clamp_product_index(product_idx, allowed_products(&exchange));

        self.show_ticket(TicketState {
            side,
            exchange,
            tradingsymbol,
            instrument_token,
            modify: None,
            kind: TicketKind::Regular,
            qty: seed_qty(seeded, lot_size).into(),
            price: ltp
                .map(|p| tick_price(p, tick_size))
                .unwrap_or_default()
                .into(),
            trigger: TextInput::default(),
            gtt_price_is_default: false,
            gtt_oco: false,
            gtt_single_is_target: false,
            gtt_trailing: false,
            trailing_points: TextInput::default(),
            trigger2: TextInput::default(),
            price2: TextInput::default(),
            qty2: TextInput::default(),

            order_type: prefs.map_or(OrderType::Limit, |p| p.order_type),
            product: product_idx,
            validity: prefs.map_or(0, |p| p.validity),
            validity_ttl: prefs.map_or(0, |p| p.validity_ttl),
            focus: TicketField::Quantity,
            issue: None,
            viewport: FormViewport::default(),
            tick_size,
            lot_size,
            freeze_quantity: freeze_qty,
            max_order_quantity: max_order_qty,
            autoslice: prefs.is_some_and(|p| p.autoslice),
            market_protection: true,
            variety: 0,
            before_cover: None,
            iceberg_legs: "2".into(),
            fno_quantity_key,
            closing: None,
        });
    }

    pub(in crate::tui::app) fn open_auction_ticket(&mut self, auction: AuctionHolding) {
        if self.trading_disabled() {
            return;
        }
        let holding = auction;
        let specs = self
            .order_instruments()
            .and_then(|store| {
                store.by_token(holding.instrument_token).or_else(|| {
                    store
                        .by_exact_symbol(&holding.tradingsymbol)
                        .into_iter()
                        .find(|instrument| {
                            instrument.exchange.eq_ignore_ascii_case(&holding.exchange)
                        })
                })
            })
            .map(|instrument| {
                (
                    instrument.tick_size,
                    instrument.lot_size,
                    instrument.freeze_quantity.filter(|quantity| *quantity > 0),
                    instrument
                        .max_order_quantity
                        .filter(|quantity| *quantity > 0),
                )
            })
            .filter(|(_, lot_size, _, _)| *lot_size > 0);
        let Some((tick_size, lot_size, freeze_quantity, max_order_quantity)) = specs else {
            self.toast(
                ToastLevel::Info,
                format!(
                    "an auction order needs the exact tick and lot sizes, but {}",
                    self.instrument_missing_reason()
                ),
            );
            return;
        };
        let price = self
            .live_ltp(holding.instrument_token)
            .unwrap_or(holding.last_price);
        let closing = Closing {
            row: ClosingRow::Auction {
                number: holding.auction_number.clone(),
                quantity: holding.quantity,
            },
            side: Side::Sell,
        };
        self.show_ticket(TicketState {
            side: Side::Sell,
            exchange: holding.exchange,
            tradingsymbol: holding.tradingsymbol,
            instrument_token: holding.instrument_token,
            modify: None,
            kind: TicketKind::Auction {
                auction_number: holding.auction_number,
            },
            qty: if holding.quantity == 0 {
                TextInput::default()
            } else {
                seed_qty(holding.quantity.abs(), lot_size).into()
            },
            price: if price > 0.0 {
                tick_price(price, tick_size).into()
            } else {
                TextInput::default()
            },
            trigger: TextInput::default(),
            gtt_price_is_default: false,
            gtt_oco: false,
            gtt_single_is_target: false,
            gtt_trailing: false,
            trailing_points: TextInput::default(),
            trigger2: TextInput::default(),
            price2: TextInput::default(),
            qty2: TextInput::default(),
            order_type: OrderType::Limit,
            product: 0,
            validity: 0,
            validity_ttl: 0,
            focus: TicketField::Quantity,
            issue: None,
            viewport: FormViewport::default(),
            tick_size,
            lot_size,
            freeze_quantity,
            max_order_quantity,
            autoslice: false,
            market_protection: false,
            variety: 0,
            before_cover: None,
            iceberg_legs: "2".into(),
            fno_quantity_key: None,
            closing: Some(closing),
        });
    }

    pub(in crate::tui::app) fn open_modify_ticket(&mut self, order: &Order) {
        if self.trading_disabled() {
            return;
        }
        if self.order_writes.contains(&order.order_id) {
            self.toast_still_changing("order");
            return;
        }
        let Some((tick_size, lot_size, freeze_qty, max_order_qty)) =
            self.order_specs(order.instrument_token)
        else {
            return;
        };
        let side = if order.transaction_type == "SELL" {
            Side::Sell
        } else {
            Side::Buy
        };
        let variety = if order.variety.is_empty() {
            "regular".to_string()
        } else {
            order.variety.clone()
        };
        let quantity_editable = !matches!(variety.as_str(), "iceberg" | "co");
        let order_type = known_order_type(order);
        self.show_ticket(TicketState {
            side,
            exchange: order.exchange.clone(),
            tradingsymbol: order.tradingsymbol.clone(),
            instrument_token: order.instrument_token,
            modify: Some(ModifyTarget {
                parent_order_id: order.parent_order_id.clone(),
                order_id: order.order_id.clone(),
                variety,
                quantity_editable,
                seen: SeenOrder::of(order),
                order_type,
                product: order.product.clone(),
                validity: validity_label(&order.validity, order.validity_ttl),
            }),
            kind: TicketKind::Regular,
            qty: order.quantity.to_string().into(),
            price: if order.price > 0.0 {
                tick_price(order.price, tick_size).into()
            } else {
                TextInput::default()
            },
            trigger: if order.trigger_price > 0.0 {
                tick_price(order.trigger_price, tick_size).into()
            } else {
                TextInput::default()
            },
            gtt_price_is_default: false,
            gtt_oco: false,
            gtt_single_is_target: false,
            gtt_trailing: false,
            trailing_points: TextInput::default(),
            trigger2: TextInput::default(),
            price2: TextInput::default(),
            qty2: TextInput::default(),
            order_type,
            product: 0,
            validity: 0,
            validity_ttl: 0,
            focus: TicketField::Quantity,
            issue: None,
            viewport: FormViewport::default(),
            tick_size,
            lot_size,
            freeze_quantity: freeze_qty,
            max_order_quantity: max_order_qty,
            autoslice: false,
            market_protection: true,
            variety: 0,
            before_cover: None,
            iceberg_legs: "2".into(),
            fno_quantity_key: None,
            closing: None,
        });
    }

    pub(in crate::tui::app) fn resolve_default_product(&self, exchange: &str) -> usize {
        self.default_product
            .unwrap_or_else(|| default_product_index(exchange))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "a GTT seeds an instrument, an order leg and an optional trigger"
    )]
    pub(in crate::tui::app) fn open_gtt_ticket(
        &mut self,
        side: Side,
        exchange: String,
        tradingsymbol: String,
        instrument_token: u32,
        qty: i64,
        product: Option<&str>,
        price: Option<f64>,
        trigger: Option<f64>,
        modify: Option<GttTarget>,
    ) {
        if self.trading_disabled() {
            return;
        }
        let Some((tick_size, lot_size, freeze_qty, max_order_qty)) =
            self.order_specs(instrument_token)
        else {
            return;
        };
        let ltp = self.live_ltp(instrument_token);

        // The caller's product belongs to a holding or an existing GTT, so only a
        // default may be swapped for one the exchange allows.
        let product_idx = product
            .and_then(|p| PRODUCTS.iter().position(|candidate| *candidate == p))
            .unwrap_or_else(|| {
                let default = self
                    .ticket_prefs
                    .get(&segment_class(&exchange))
                    .map_or_else(|| self.resolve_default_product(&exchange), |p| p.product);
                clamp_product_index(default, allowed_gtt_products(&exchange))
            });
        let use_default_price = price.is_none();
        let price = match price {
            Some(p) if p > 0.0 => tick_price(p, tick_size),
            _ => ltp.map(|p| tick_price(p, tick_size)).unwrap_or_default(),
        };

        let trigger = match trigger {
            Some(t) if t > 0.0 => tick_price(t, tick_size),
            _ => self
                .seed_gtt_trigger(instrument_token, tick_size)
                .unwrap_or_default(),
        };
        let price = if side == Side::Buy && modify.is_none() && use_default_price {
            trigger.clone()
        } else {
            price
        };
        let gtt_price_is_default = modify.is_none() && use_default_price;
        self.show_ticket(TicketState {
            side,
            exchange,
            tradingsymbol,
            instrument_token,
            modify: None,
            kind: TicketKind::Gtt { modify },
            qty: seed_qty(qty, lot_size).into(),
            price: price.into(),
            trigger: trigger.into(),
            gtt_price_is_default,
            gtt_oco: false,
            gtt_single_is_target: false,
            gtt_trailing: false,
            trailing_points: TextInput::default(),
            trigger2: TextInput::default(),
            price2: TextInput::default(),
            qty2: TextInput::default(),
            order_type: OrderType::Limit,
            product: product_idx,
            validity: 0,
            validity_ttl: 0,
            focus: TicketField::Quantity,
            issue: None,
            viewport: FormViewport::default(),
            tick_size,
            lot_size,
            freeze_quantity: freeze_qty,
            max_order_quantity: max_order_qty,
            autoslice: false,
            market_protection: false,
            variety: 0,
            before_cover: None,
            iceberg_legs: "2".into(),
            fno_quantity_key: None,
            closing: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::test_support::{master_inst, sample_order, test_app};
    use super::super::super::{App, Modal, Side};
    use crate::tui::app::modals::TicketPrefs;
    use crate::tui::app::segment_class;
    use crate::tui::data::{DataEvent, Order};
    use crate::tui::instruments::InstrumentStore;
    use crate::tui::ticket::{build_confirm, wire_form};
    use kiteconnect::OrderType;
    use std::sync::Arc;

    fn cds_order() -> Order {
        {
            let mut row = sample_order("OPEN");
            row.exchange = "CDS".into();
            row.tradingsymbol = "USDINR26SEPFUT".into();
            row.instrument_token = 7001;
            row.order_type = "LIMIT".into();
            row.product = "NRML".into();
            row.price = 83.1475;
            row
        }
    }

    fn cds_master() -> DataEvent {
        let mut future = master_inst("CDS", "CDS-FUT", "USDINR26SEPFUT", 7001);
        future.tick_size = 0.0025;
        DataEvent::Instruments(Ok(Arc::new(InstrumentStore::new(vec![future]))))
    }

    #[test]
    fn a_modify_shows_the_validity_the_order_has() {
        for (validity, ttl, shown) in [
            ("TTL", Some(20), "TTL 20m"),
            ("TTL", Some(5), "TTL 5m"),
            ("DAY", Some(0), "DAY"),
            ("IOC", None, "IOC"),
        ] {
            let mut app = test_app();
            app.on_data(cds_master());
            let mut order = cds_order();
            order.validity = validity.into();
            order.validity_ttl = ttl;
            app.open_modify_ticket(&order);
            let Some(Modal::Ticket(state)) = app.modals.last() else {
                panic!("expected modify ticket");
            };
            let confirm = build_confirm(state, None, 0).unwrap();
            assert!(
                confirm
                    .lines
                    .contains(&("Validity".to_string(), format!("{shown} (unchanged)"))),
                "{:?}",
                confirm.lines
            );
        }
    }

    #[tokio::test]
    async fn every_ticket_asks_for_the_price_of_its_instrument() {
        fn open_modify(app: &mut App) {
            app.open_modify_ticket(&cds_order());
        }
        fn open_new(app: &mut App) {
            app.open_ticket(
                Side::Buy,
                "CDS".into(),
                "USDINR26SEPFUT".into(),
                7001,
                0,
                None,
            );
        }
        for open in [open_new, open_modify, open_cds_gtt_modify] {
            let mut app = test_app();
            app.on_data(cds_master());
            let (ticker, _events) = app
                .client
                .ticker()
                .url("ws://127.0.0.1:9".parse().unwrap())
                .spawn()
                .unwrap();
            app.ticker = Some(ticker);
            assert!(!app.last_subs.contains_key(&7001));
            open(&mut app);
            assert!(app.last_subs.contains_key(&7001));
        }
    }

    fn refused_for_specs(app: &App) -> bool {
        app.modals.is_empty()
            && app
                .toasts()
                .iter()
                .any(|toast| toast.text.contains("tick and lot sizes"))
    }

    fn open_cds_gtt_modify(app: &mut App) {
        app.open_gtt_ticket(
            Side::Sell,
            "CDS".to_string(),
            "USDINR26SEPFUT".to_string(),
            7001,
            1,
            Some("NRML"),
            Some(83.1475),
            Some(83.1225),
            Some(5.into()),
        );
    }

    #[test]
    fn a_fresh_market_ticket_sends_market_protection() {
        let mut app = test_app();
        app.on_data(DataEvent::Instruments(Ok(Arc::new(InstrumentStore::new(
            vec![master_inst("NSE", "NSE", "INFY", 408_065)],
        )))));
        app.ticket_prefs.insert(
            segment_class("NSE"),
            TicketPrefs {
                product: 0,
                autoslice: false,
                order_type: OrderType::Market,
                validity: 0,
                validity_ttl: 0,
            },
        );
        app.open_ticket(
            Side::Buy,
            "NSE".to_string(),
            "INFY".to_string(),
            408_065,
            1,
            Some("CNC"),
        );
        let Some(Modal::Ticket(state)) = app.modals.last() else {
            panic!("the ticket opens");
        };
        assert_eq!(state.order_type, OrderType::Market);
        let form = wire_form(&build_confirm(state, None, 0).unwrap().action);
        assert!(form.contains(&("market_protection".to_string(), "-1".to_string())));
    }

    #[test]
    fn a_modify_before_the_master_loads_is_refused_not_rounded() {
        let mut app = test_app();
        assert!(app.instruments.is_none());
        app.open_modify_ticket(&cds_order());
        assert!(refused_for_specs(&app), "Modify opened on a guessed tick");

        app.on_data(cds_master());
        app.open_modify_ticket(&cds_order());
        let Some(Modal::Ticket(state)) = app.modals.last() else {
            panic!("Modify opens once the master is loaded");
        };
        assert_eq!(state.price, "83.1475");
        let confirm = build_confirm(state, None, 0).expect("the untouched modify is valid");
        let form = wire_form(&confirm.action);
        assert!(form.contains(&("price".to_string(), "83.1475".to_string())));
    }

    #[test]
    fn a_contract_missing_from_the_previous_days_list_points_to_the_failed_load() {
        let mut app = test_app();
        app.on_data(cds_master());
        let refusal = |app: &mut App| {
            assert!(app.order_specs(9999).is_none());
            app.toasts().back().unwrap().text.clone()
        };
        assert!(refusal(&mut app).contains("has none for this contract"));

        app.on_data(DataEvent::Instruments(Err("master download failed".into())));
        let text = refusal(&mut app);
        assert!(
            text.contains("did not load") && text.contains("Ctrl-R"),
            "{text}"
        );

        app.on_data(cds_master());
        assert!(refusal(&mut app).contains("has none for this contract"));
    }

    #[test]
    fn a_new_ticket_before_the_master_loads_is_refused_not_guessed() {
        let open: [fn(&mut App); 2] = [
            |app| {
                app.open_ticket(
                    Side::Buy,
                    "CDS".to_string(),
                    "USDINR26SEPFUT".to_string(),
                    7001,
                    0,
                    Some("NRML"),
                );
            },
            |app| {
                app.open_gtt_ticket(
                    Side::Buy,
                    "CDS".to_string(),
                    "USDINR26SEPFUT".to_string(),
                    7001,
                    0,
                    Some("NRML"),
                    None,
                    None,
                    None,
                );
            },
        ];
        for open in open {
            let mut app = test_app();
            assert!(app.instruments.is_none());
            open(&mut app);
            assert!(refused_for_specs(&app), "opened on a guessed tick and lot");

            let mut future = master_inst("CDS", "CDS-FUT", "USDINR26SEPFUT", 7001);
            future.tick_size = 0.0025;
            future.lot_size = 1000;
            future.freeze_quantity = Some(10_000);
            app.on_data(DataEvent::Instruments(Ok(Arc::new(InstrumentStore::new(
                vec![future],
            )))));
            open(&mut app);
            let Some(Modal::Ticket(state)) = app.modals.last() else {
                panic!("the ticket opens once the master is loaded");
            };
            assert_eq!(
                (
                    state.tick_size,
                    state.lot_size,
                    state.freeze_quantity,
                    &*state.qty
                ),
                (0.0025, 1000, Some(10_000), "1000")
            );
        }
    }

    #[test]
    fn a_gtt_modify_without_the_contracts_tick_is_refused() {
        let mut app = test_app();
        app.on_data(DataEvent::Instruments(Err("master download failed".into())));
        open_cds_gtt_modify(&mut app);
        assert!(
            refused_for_specs(&app),
            "GTT modify opened on a guessed tick"
        );

        app.instruments = Some(Arc::new(InstrumentStore::new(vec![master_inst(
            "NSE", "NSE", "INFY", 408_065,
        )])));
        app.open_modify_ticket(&cds_order());
        assert!(refused_for_specs(&app), "the token is not in the master");

        app.open_gtt_ticket(
            Side::Buy,
            "NSE".to_string(),
            "INFY".to_string(),
            1,
            1,
            None,
            Some(1500.0),
            Some(1490.0),
            None,
        );
        assert!(app.modals.is_empty(), "a new GTT opened on a guessed tick");

        app.on_data(cds_master());
        open_cds_gtt_modify(&mut app);
        let Some(Modal::Ticket(state)) = app.modals.last() else {
            panic!("GTT modify opens once the tick is known");
        };
        assert_eq!((&*state.price, &*state.trigger), ("83.1475", "83.1225"));
    }
}
