use super::{AlertListSequence, AppEvent, DataEvent, KiteConnect, api_err, order_is_open};
use crate::app_api::portfolio;
use kiteconnect::{Call, Error};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resource {
    Orders,
    Positions,
    Holdings,
    Mf,
    Margins,
    Auctions,
    Gtt,
    Alerts,
}

impl Resource {
    pub async fn fetch(
        self,
        client: &KiteConnect,
        etag: Option<kiteconnect::EntityTag>,
        requests: &AtomicU64,
    ) -> AppEvent {
        match self {
            Self::Orders => {
                self.read(client.orders(), etag, |result| {
                    DataEvent::Orders(result.map(|mut orders| {
                        orders.sort_by(|a, b| {
                            order_is_open(b)
                                .cmp(&order_is_open(a))
                                .then_with(|| b.order_timestamp.cmp(&a.order_timestamp))
                        });
                        orders
                    }))
                })
                .await
            }
            Self::Positions => {
                self.read(client.positions(), etag, DataEvent::Positions)
                    .await
            }
            Self::Holdings => {
                self.read(client.holdings(), etag, DataEvent::Holdings)
                    .await
            }
            Self::Mf => {
                self.read(portfolio::mf_holdings_call(client), etag, |result| {
                    DataEvent::MfHoldings(
                        result.and_then(|v| portfolio::decode_mf_holdings(v).map_err(api_err)),
                    )
                })
                .await
            }
            Self::Auctions => {
                self.read(client.auction_instruments(), etag, DataEvent::Auctions)
                    .await
            }
            Self::Margins => {
                self.read(client.margins(), etag, |v| {
                    DataEvent::Margins(v.map(Box::new))
                })
                .await
            }
            Self::Gtt => self.read(client.gtts(), etag, DataEvent::Gtts).await,
            Self::Alerts => {
                let sequence = AlertListSequence(requests.fetch_add(1, Ordering::Relaxed) + 1);
                self.read(
                    client.alerts(&std::collections::HashMap::new()),
                    etag,
                    |result| DataEvent::Alerts { sequence, result },
                )
                .await
            }
        }
    }

    async fn read<T>(
        self,
        call: Call<T>,
        etag: Option<kiteconnect::EntityTag>,
        event: impl FnOnce(Result<T, String>) -> DataEvent,
    ) -> AppEvent {
        let call = match &etag {
            Some(tag) => call.if_none_match(tag.clone()),
            None => call,
        };
        match call.with_etag().await {
            Ok((value, Some(etag))) => AppEvent::Validated {
                resource: self,
                etag,
                data: Some(event(Ok(value))),
            },
            Ok((value, _)) => AppEvent::Data(event(Ok(value))),
            Err(error) => {
                if let Error::Http { status: 304, .. } = error
                    && let Some(etag) = etag
                {
                    return AppEvent::Validated {
                        resource: self,
                        etag,
                        data: None,
                    };
                }
                AppEvent::Data(event(Err(api_err(error))))
            }
        }
    }

    #[cfg(test)]
    pub async fn fixture(self, client: &KiteConnect) -> DataEvent {
        match self.fetch(client, None, &AtomicU64::new(0)).await {
            AppEvent::Data(event) => event,
            other => panic!("expected untagged book, got {other:?}"),
        }
    }
}
