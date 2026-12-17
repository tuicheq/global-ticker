// Copyright (C) 2026  Braiins Forge s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

//! Yahoo Finance chart endpoint: request building and reply parsing.
//!
//! One `v8/finance/chart` reply carries the candles, the instrument's
//! display name, its currency and today's regular trading session, so
//! this widget needs a single poll per row where Ticker List needs two
//! (Nexus prices + Nexus reference).
//!
//! Symbols are Yahoo's own: `AAPL`, `CSPX.L`, `MEUD.PA`, `EMIM.AS`,
//! `CEZ.PR`, `BTC-USD`, `EURUSD=X`, `^GSPC`.

use bmc_wasm_sdk::url::join_path_segments;
use prices::candle::{CandleBar, Candles, JsonLookup};
use prices::fetch::FetchClass;
use prices::format::push_uint;
use prices::period::Period;

pub const YAHOO_BASE: &str = "https://query1.finance.yahoo.com/v8/finance/chart/";

/// Yahoo refuses (429) bare clients, so present as a browser.
pub const HEADERS: &str =
    "User-Agent: Mozilla/5.0 (X11; Linux armv7l) BraiinsDeck\nAccept: application/json";

/// The Yahoo `range`/`interval` asked for each period, plus how much of the
/// reply to keep, counted back from its last bar. Trimming from the last bar
/// rather than from "now" keeps a closed market showing its last session
/// instead of an empty window.
struct Query {
    range: &'static str,
    interval: &'static str,
    keep_secs: Option<i64>,
}

fn query(period: Period) -> Query {
    match period {
        Period::H1 => Query {
            range: "1d",
            interval: "2m",
            keep_secs: Some(3_600),
        },
        Period::D1 => Query {
            range: "2d",
            interval: "15m",
            keep_secs: Some(86_400),
        },
        Period::D7 => Query {
            range: "7d",
            interval: "1h",
            keep_secs: None,
        },
        Period::Mo1 => Query {
            range: "1mo",
            interval: "1d",
            keep_secs: None,
        },
    }
}

#[must_use]
pub fn chart_url(symbol: &str, period: Period) -> String {
    let q = query(period);
    let mut url = join_path_segments(YAHOO_BASE, &[symbol]);
    url.push_str("?range=");
    url.push_str(q.range);
    url.push_str("&interval=");
    url.push_str(q.interval);
    url.push_str("&includePrePost=false");
    url
}

/// Yahoo answers 404 for an unknown symbol and 429 when it throttles.
#[must_use]
pub fn classify(status: u32) -> FetchClass {
    match status {
        200..=299 => FetchClass::Ok,
        400 | 422 => FetchClass::InputError,
        404 => FetchClass::NotFound,
        429 | 503 => FetchClass::Backoff,
        _ => FetchClass::Transient,
    }
}

/// Everything one chart reply says about a row.
#[derive(Debug, Default)]
pub struct Chart {
    /// `None` when the reply holds no usable bar (empty window).
    pub candles: Option<Candles>,
    pub name: Option<String>,
    pub is_market_open: Option<bool>,
}

const RESULT: &str = "/chart/result/0";
const PARSE_GUARD: usize = 4_096;

fn path(buf: &mut String, parts: &[&str], index: Option<usize>) {
    buf.clear();
    buf.push_str(RESULT);
    for part in parts {
        buf.push('/');
        buf.push_str(part);
    }
    if let Some(index) = index {
        buf.push('/');
        push_uint(buf, u64::try_from(index).expect("BUG: index fits u64"));
    }
}

/// Parse a 2xx chart reply. `now_secs` decides whether the market is open.
#[must_use]
pub fn parse_chart(json: &impl JsonLookup, now_secs: i64) -> Option<Chart> {
    // A 2xx without a result is schema drift, not an empty window.
    json.str(&[RESULT, "/meta/symbol"].concat())?;

    let quote = ["indicators", "quote", "0"];
    let mut buf = String::new();
    let mut bars = Vec::new();
    for i in 0..PARSE_GUARD {
        path(&mut buf, &["timestamp"], Some(i));
        let Some(t_secs) = json.i64(&buf) else { break };
        let field = |buf: &mut String, name: &str| {
            path(buf, &[quote[0], quote[1], quote[2], name], Some(i));
            json.f64(buf).filter(|v| v.is_finite())
        };
        // Yahoo pads gaps (auctions, halts) with nulls: skip those buckets.
        let Some(close) = field(&mut buf, "close") else {
            continue;
        };
        let open = field(&mut buf, "open").unwrap_or(close);
        let high = field(&mut buf, "high").unwrap_or(close.max(open));
        let low = field(&mut buf, "low").unwrap_or(close.min(open));
        let volume = field(&mut buf, "volume");
        bars.push(CandleBar {
            t_secs,
            open,
            high,
            low,
            close,
            volume,
        });
    }

    let period_keep = json
        .str(&[RESULT, "/meta/dataGranularity"].concat())
        .and_then(|g| keep_for_granularity(&g, json));
    if let (Some(keep), Some(last)) = (period_keep, bars.last().map(|b| b.t_secs)) {
        bars.retain(|b| b.t_secs > last - keep);
    }
    if bars.len() > prices::candle::MAX_CANDLES {
        bars.drain(..bars.len() - prices::candle::MAX_CANDLES);
    }

    let meta = |name: &str| {
        json.str(&[RESULT, "/meta/", name].concat())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    };
    let currency = meta("currency");
    let name = meta("shortName").or_else(|| meta("longName"));

    let start = json.i64(&[RESULT, "/meta/currentTradingPeriod/regular/start"].concat());
    let end = json.i64(&[RESULT, "/meta/currentTradingPeriod/regular/end"].concat());
    let is_market_open = match (start, end) {
        (Some(start), Some(end)) => Some((start..end).contains(&now_secs)),
        _ => None,
    };

    Some(Chart {
        candles: (!bars.is_empty()).then(|| Candles {
            bars,
            quote_currency: currency.clone(),
        }),
        name: Some(label(name.as_deref(), currency.as_deref())).filter(|s| !s.is_empty()),
        is_market_open,
    })
}

/// The reply echoes the interval it served; map it back to how much to keep.
fn keep_for_granularity(granularity: &str, json: &impl JsonLookup) -> Option<i64> {
    let range = json.str(&[RESULT, "/meta/range"].concat())?;
    [Period::H1, Period::D1, Period::D7, Period::Mo1]
        .into_iter()
        .map(query)
        .find(|q| q.interval == granularity && q.range == range)
        .and_then(|q| q.keep_secs)
}

/// The line under the symbol: "CEZ · CZK".
fn label(name: Option<&str>, currency: Option<&str>) -> String {
    match (name, currency) {
        (Some(name), Some(cur)) => [name, " · ", cur].concat(),
        (Some(name), None) => name.to_owned(),
        (None, Some(cur)) => cur.to_owned(),
        (None, None) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::wasm_test;

    use super::*;

    struct Doc(serde_json::Value);

    impl JsonLookup for Doc {
        fn str(&self, path: &str) -> Option<String> {
            self.0.pointer(path)?.as_str().map(str::to_owned)
        }
        fn i64(&self, path: &str) -> Option<i64> {
            self.0.pointer(path)?.as_i64()
        }
        fn f64(&self, path: &str) -> Option<f64> {
            self.0.pointer(path)?.as_f64()
        }
        fn bool(&self, path: &str) -> Option<bool> {
            self.0.pointer(path)?.as_bool()
        }
    }

    fn reply(range: &str, granularity: &str, ts: &[i64], close: &[Option<f64>]) -> Doc {
        Doc(serde_json::json!({
            "chart": { "result": [{
                "meta": {
                    "symbol": "CEZ.PR",
                    "currency": "CZK",
                    "shortName": "CEZ",
                    "range": range,
                    "dataGranularity": granularity,
                    "currentTradingPeriod": { "regular": { "start": 100, "end": 200 } }
                },
                "timestamp": ts,
                "indicators": { "quote": [{
                    "open": close, "high": close, "low": close, "close": close, "volume": close
                }]}
            }], "error": null }
        }))
    }

    #[wasm_test]
    fn url_keeps_dots_carets_and_equals_in_one_segment() {
        assert_eq!(
            chart_url("CEZ.PR", Period::D7),
            "https://query1.finance.yahoo.com/v8/finance/chart/CEZ.PR?range=7d&interval=1h&includePrePost=false"
        );
        assert!(chart_url("^GSPC", Period::D1).contains("/%5EGSPC?"));
        assert!(chart_url("EURUSD=X", Period::D1).contains("/EURUSD%3DX?"));
        assert!(chart_url("../x", Period::D1).contains("/..%2Fx?"));
    }

    #[wasm_test]
    fn statuses_map_like_nexus_plus_throttling() {
        assert_eq!(classify(200), FetchClass::Ok);
        assert_eq!(classify(404), FetchClass::NotFound);
        assert_eq!(classify(429), FetchClass::Backoff);
        assert_eq!(classify(500), FetchClass::Transient);
    }

    #[wasm_test]
    fn null_buckets_are_skipped_and_meta_is_read() {
        let doc = reply("7d", "1h", &[10, 20, 30], &[Some(1.0), None, Some(3.0)]);
        let chart = parse_chart(&doc, 150).expect("valid reply");
        let candles = chart.candles.expect("two bars");
        assert_eq!(candles.bars.len(), 2);
        assert_eq!(candles.quote_currency.as_deref(), Some("CZK"));
        assert_eq!(chart.name.as_deref(), Some("CEZ · CZK"));
        assert_eq!(chart.is_market_open, Some(true));
        assert_eq!(
            parse_chart(&doc, 250)
                .expect("BUG: valid reply")
                .is_market_open,
            Some(false)
        );
    }

    #[wasm_test]
    fn short_periods_keep_only_their_window_back_from_the_last_bar() {
        let ts = [0, 1_000, 4_000, 5_000];
        let doc = reply("1d", "2m", &ts, &[Some(1.0); 4]);
        let bars = parse_chart(&doc, 0)
            .expect("BUG: valid reply")
            .candles
            .expect("BUG: two bars in the window")
            .bars;
        assert_eq!(
            bars.iter().map(|b| b.t_secs).collect::<Vec<_>>(),
            [4_000, 5_000]
        );
    }

    #[wasm_test]
    fn an_empty_window_still_names_the_instrument() {
        let doc = reply("1d", "2m", &[], &[]);
        let chart = parse_chart(&doc, 0).expect("resolved instrument");
        assert!(chart.candles.is_none());
        assert!(chart.name.is_some());
    }

    #[wasm_test]
    fn a_reply_without_result_is_unusable() {
        let doc = Doc(serde_json::json!({ "chart": { "result": null, "error": null } }));
        assert!(parse_chart(&doc, 0).is_none());
    }
}
