use kiteconnect::{KiteConnect, MfHolding, Request};
use serde::Deserialize;
use serde::de::Error as _;
use serde_json::Value;

const AUTHORISE_PATH: &str = "/portfolio/holdings/authorise";
const AUTHORISE_PAGE: &str = "https://kite.zerodha.com/connect/portfolio/authorise/holdings";

/// Starts a CDSL authorisation of all demat holdings and returns the link where the user
/// finishes it. Nothing is authorised until they enter their TPIN and OTP there.
///
/// # Errors
/// Returns an error if the request fails or the response has no request ID.
pub async fn authorise_holdings(client: &KiteConnect) -> kiteconnect::Result<String> {
    let request =
        Request::post(AUTHORISE_PATH).form([("overnight", "true"), ("transfer_type", "")]);
    authorisation_link(&client.call(request).await?, client.api_key())
}

fn authorisation_link(response: &Value, api_key: &str) -> kiteconnect::Result<String> {
    let request_id = response["request_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| kiteconnect::Error::Decode {
            path: AUTHORISE_PATH.to_string(),
            source: serde_json::Error::custom("missing request_id"),
        })?;
    let mut url = url::Url::parse(AUTHORISE_PAGE).expect("valid authorisation URL");
    url.path_segments_mut()
        .expect("authorisation URL has a host")
        .push(api_key)
        .push(request_id);
    Ok(url.to_string())
}

/// A fund as `/portfolio/holdings/mf` sends it: pledged units are not in `quantity`.
#[derive(Deserialize)]
struct MfRow {
    #[serde(flatten)]
    holding: MfHolding,
    #[serde(default)]
    collateral_quantity: f64,
}

/// Mutual-fund holdings used by the TUI. `quantity` is every unit held, pledged or not.
///
/// # Errors
/// Returns an error if the request fails or the response cannot be decoded.
pub async fn mf_holdings(client: &KiteConnect) -> kiteconnect::Result<Vec<MfHolding>> {
    let data = client.call(Request::get("/portfolio/holdings/mf")).await?;
    let rows: Vec<MfRow> =
        serde_json::from_value(data).map_err(|source| kiteconnect::Error::Decode {
            path: "/portfolio/holdings/mf".to_string(),
            source,
        })?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let mut holding = row.holding;
            holding.quantity += row.collateral_quantity;
            holding
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::authorisation_link;
    use serde_json::json;

    #[test]
    fn the_authorisation_link_has_the_api_key_and_request_id() {
        assert_eq!(
            authorisation_link(&json!({"request_id": "request-42"}), "test-key").unwrap(),
            "https://kite.zerodha.com/connect/portfolio/authorise/holdings/test-key/request-42"
        );
        for response in [json!({}), json!({"request_id": ""}), json!(null)] {
            assert!(
                authorisation_link(&response, "test-key").is_err(),
                "{response}"
            );
        }
    }
}
