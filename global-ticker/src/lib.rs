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
//
// Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
// to grant any party a license to this program, or any part thereof,
// under any terms, and such a grant shall be considered distinct from
// the grant above.

//! Global Ticker widget: Ticker List's layout fed by Yahoo Finance, so it
//! takes any Yahoo symbol (`CSPX.L`, `MEUD.PA`, `EMIM.AS`, `CEZ.PR`,
//! `BTC-USD`, `^GSPC`). Up to 8 rows, each an independently-fetched symbol:
//! symbol + name and currency + sparkline + price + signed change.
//! Medium and Large can reverse that pair so the name leads.
//! One bad symbol degrades only its own row.

pub mod fixtures;
pub mod layout;
mod manifest_params;
pub mod model;
#[cfg(any(target_arch = "wasm32", feature = "scene", test))]
pub mod render;
#[cfg(any(target_arch = "wasm32", test))]
mod symbols;
#[cfg(any(target_arch = "wasm32", test))]
mod yahoo;

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowOrigin {
    Kept,
    MovedFrom(usize),
    Fresh,
}

#[cfg(any(target_arch = "wasm32", test))]
fn row_origins(previous: &[String], current: &[String]) -> [RowOrigin; symbols::MAX_SYMBOLS] {
    let mut origins = [RowOrigin::Kept; symbols::MAX_SYMBOLS];
    let mut used = [false; symbols::MAX_SYMBOLS];
    for (index, slot) in origins.iter_mut().enumerate() {
        let before = previous.get(index);
        let now = current.get(index);
        if before.is_none() && now.is_none() {
            continue;
        }
        if before == now {
            used[index] = true;
        } else {
            *slot = RowOrigin::Fresh;
        }
    }
    for (index, symbol) in current.iter().enumerate() {
        if origins[index] == RowOrigin::Kept {
            continue;
        }
        let moved_from = previous
            .iter()
            .zip(&used)
            .position(|(before, taken)| !taken && before == symbol);
        if let Some(from) = moved_from {
            used[from] = true;
            origins[index] = RowOrigin::MovedFrom(from);
        }
    }
    origins
}

/// Lay the previous per-row values out in the new row order.
#[cfg(any(target_arch = "wasm32", test))]
fn rearranged<T>(previous: Vec<T>, origins: &[RowOrigin], fresh: impl Fn() -> T) -> Vec<T> {
    let mut previous: Vec<Option<T>> = previous.into_iter().map(Some).collect();
    origins
        .iter()
        .enumerate()
        .map(|(index, origin)| {
            let source = match origin {
                RowOrigin::Kept => index,
                RowOrigin::MovedFrom(from) => *from,
                RowOrigin::Fresh => return fresh(),
            };
            previous
                .get_mut(source)
                .and_then(Option::take)
                .unwrap_or_else(&fresh)
        })
        .collect()
}

/// Each previous row's new place, so a row's polls travel with its symbol
/// and keep their schedule and staleness; a new symbol takes the polls
/// a dropped one left free.
#[cfg(any(target_arch = "wasm32", test))]
fn poll_rows(origins: &[RowOrigin; symbols::MAX_SYMBOLS]) -> [usize; symbols::MAX_SYMBOLS] {
    let mut rows: [usize; symbols::MAX_SYMBOLS] = std::array::from_fn(|slot| slot);
    let mut taken = [false; symbols::MAX_SYMBOLS];
    for (row, origin) in origins.iter().enumerate() {
        match origin {
            RowOrigin::Kept => taken[row] = true,
            RowOrigin::MovedFrom(from) => {
                rows[*from] = row;
                taken[*from] = true;
            }
            RowOrigin::Fresh => {}
        }
    }
    let mut free = (0..symbols::MAX_SYMBOLS).filter(|slot| !taken[*slot]);
    for (row, origin) in origins.iter().enumerate() {
        if *origin == RowOrigin::Fresh
            && let Some(slot) = free.next()
        {
            rows[slot] = row;
        }
    }
    rows
}

/// Put per-row items in their new order, given each one's new row.
#[cfg(any(target_arch = "wasm32", test))]
fn in_row_order<T>(items: Vec<T>, rows: &[usize]) -> Vec<T> {
    let mut placed: Vec<(usize, T)> = rows.iter().copied().zip(items).collect();
    placed.sort_by_key(|(row, _)| *row);
    placed.into_iter().map(|(_, item)| item).collect()
}

/// A moved row's poll keeps fetching where it goes, unless it sat past
/// the size's capacity, where its poll lay dormant.
#[cfg(any(target_arch = "wasm32", test))]
fn refetches_price(origin: RowOrigin, capacity: usize, period_changed: bool) -> bool {
    period_changed
        || match origin {
            RowOrigin::Kept => false,
            RowOrigin::MovedFrom(from) => from >= capacity,
            RowOrigin::Fresh => true,
        }
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::wasm_test;

    use super::*;

    #[wasm_test]
    fn every_manifest_period_token_is_a_yahoo_window() {
        // `period_of` maps the generated manifest enum onto `prices::period`
        // with an expect; this locks the two hand-maintained token tables
        // together so a drift fails here instead of panicking on-device.
        for period in manifest_params::Period::ALL {
            assert!(
                prices::period::Period::parse(period.as_manifest_value()).is_some(),
                "manifest period token {:?} has no Yahoo window",
                period.as_manifest_value()
            );
        }
        // Distinct tokens all parsing + equal counts makes the mapping a
        // bijection: every period stays reachable from the manifest.
        assert_eq!(
            manifest_params::Period::ALL.len(),
            prices::period::Period::ALL.len(),
            "the manifest ladder must expose every period"
        );
    }

    #[wasm_test]
    fn changing_one_symbol_preserves_every_other_row() {
        use RowOrigin::{Fresh, Kept};
        let previous = ["A", "B", "C"].map(str::to_owned);
        let current = ["A", "X", "C"].map(str::to_owned);
        assert_eq!(
            row_origins(&previous, &current),
            [Kept, Fresh, Kept, Kept, Kept, Kept, Kept, Kept]
        );
    }

    #[wasm_test]
    fn moving_a_symbol_carries_its_row_along() {
        use RowOrigin::{Kept, MovedFrom};
        let previous = ["A", "B", "C"].map(str::to_owned);
        let current = ["B", "A", "C"].map(str::to_owned);
        assert_eq!(
            row_origins(&previous, &current),
            [
                MovedFrom(1),
                MovedFrom(0),
                Kept,
                Kept,
                Kept,
                Kept,
                Kept,
                Kept
            ],
            "a reorder only moves rows, it must not blank them into Loading and refetch"
        );
    }

    #[wasm_test]
    fn a_dropped_last_row_resets_its_slot() {
        use RowOrigin::{Fresh, Kept};
        let previous = ["A", "B"].map(str::to_owned);
        let current = ["A"].map(str::to_owned);
        assert_eq!(
            row_origins(&previous, &current),
            [Kept, Fresh, Kept, Kept, Kept, Kept, Kept, Kept]
        );
    }

    #[wasm_test]
    fn rearranged_rows_follow_their_origins() {
        use RowOrigin::{Fresh, Kept, MovedFrom};
        let previous = vec![Some("a"), Some("b"), Some("c")];
        assert_eq!(
            rearranged(previous, &[MovedFrom(1), Fresh, Kept], || None),
            [Some("b"), None, Some("c")]
        );
    }

    #[wasm_test]
    fn a_reorder_moves_each_row_s_polls_with_it_and_refetches_none() {
        let previous = ["A", "B", "C"].map(str::to_owned);
        let current = ["B", "A", "C"].map(str::to_owned);
        let origins = row_origins(&previous, &current);
        let polls = in_row_order((0..symbols::MAX_SYMBOLS).collect(), &poll_rows(&origins));
        assert_eq!(
            polls[..3],
            [1, 0, 2],
            "each row keeps the polls that fetched its symbol"
        );
        assert!(
            origins
                .iter()
                .all(|origin| !refetches_price(*origin, symbols::MAX_SYMBOLS, false)),
            "a reorder alone must not refetch: the moved polls already hold their symbols"
        );
    }

    #[wasm_test]
    fn a_new_symbol_takes_the_polls_a_dropped_one_left() {
        let previous = ["A", "B", "C"].map(str::to_owned);
        let current = ["C", "D"].map(str::to_owned);
        let origins = row_origins(&previous, &current);
        let polls = in_row_order((0..symbols::MAX_SYMBOLS).collect(), &poll_rows(&origins));
        assert_eq!(
            polls,
            [2, 0, 1, 3, 4, 5, 6, 7],
            "every poll stays in use, once"
        );
        assert!(refetches_price(origins[1], symbols::MAX_SYMBOLS, false));
    }

    #[wasm_test]
    fn a_row_moved_in_from_past_the_capacity_refetches() {
        assert!(
            refetches_price(RowOrigin::MovedFrom(5), 4, false),
            "a row past the capacity never fetched, so its poll is dormant"
        );
        assert!(!refetches_price(RowOrigin::MovedFrom(1), 4, false));
    }

    #[wasm_test]
    fn a_period_change_refetches_even_an_unmoved_row() {
        assert!(refetches_price(RowOrigin::Kept, symbols::MAX_SYMBOLS, true));
    }

    #[wasm_test]
    fn full_layout_capacity_matches_the_registered_row_polls() {
        let (width, height) = layout::SizeBucket::Full.design_size();
        assert_eq!(
            layout::capacity(bmc_wasm_sdk::WidgetSize::from_dimensions(width, height)),
            symbols::MAX_SYMBOLS
        );
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_glue {
    use super::{
        RowOrigin, in_row_order, layout, manifest_params, model, poll_rows, rearranged,
        refetches_price, render, row_origins, symbols, yahoo,
    };
    use std::cell::RefCell;

    use bmc_wasm_sdk::*;
    use prices::fetch::FetchClass;
    use prices::period::Period;
    use prices::reference::ReferenceOutcome;
    use prices::transition::{self, Transition};

    /// Yahoo throttles eager clients; five minutes per row stays well clear.
    const PRICE_INTERVAL_MS: u32 = 300_000;

    fn reschedule_failure(handle: &PollHandle, class: FetchClass) {
        if transition::should_retry(class) {
            handle.retry();
        } else if class.uses_poll_interval() {
            handle.retry_after(PRICE_INTERVAL_MS);
        }
    }

    thread_local! {
        static SYMBOLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static STATES: RefCell<Vec<model::RowState>> = const { RefCell::new(Vec::new()) };
        static NAMES: RefCell<Vec<Option<String>>> = const { RefCell::new(Vec::new()) };
        static PRICE_HANDLES: RefCell<Vec<PollHandle>> = const { RefCell::new(Vec::new()) };
    }

    fn period_of() -> Period {
        Period::parse(
            manifest_params::Params::current()
                .period
                .as_manifest_value(),
        )
        .expect("BUG: every manifest period token is a known window")
    }

    /// Collect the `symbols` rows and carry each row's data to where its
    /// symbol now sits; only a new symbol starts from scratch.
    fn reload_symbols() -> [RowOrigin; symbols::MAX_SYMBOLS] {
        let params = manifest_params::Params::current();
        let list = symbols::collect_symbols(&params.symbols);
        let n = list.len();
        let origins = SYMBOLS.with(|symbols| {
            let mut symbols = symbols.borrow_mut();
            let origins = row_origins(&symbols, &list);
            *symbols = list;
            origins
        });
        let rows = &origins[..n];
        STATES.with(|states| {
            let mut states = states.borrow_mut();
            *states = rearranged(std::mem::take(&mut *states), rows, || {
                model::RowState::Loading
            });
        });
        NAMES.with(|names| {
            let mut names = names.borrow_mut();
            *names = rearranged(std::mem::take(&mut *names), rows, || None);
        });
        origins
    }

    /// Rows that are both configured and within the current size's capacity.
    fn enabled_rows() -> usize {
        let cap = layout::capacity(widget_size());
        SYMBOLS.with(|s| s.borrow().len()).min(cap)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn init() {
        let _ = reload_symbols();
        let price: Vec<PollHandle> = (0..symbols::MAX_SYMBOLS)
            .map(|_| {
                register_poll(
                    build_price,
                    on_price_reply,
                    PollConfig {
                        interval_ms: Some(PRICE_INTERVAL_MS),
                        ..PollConfig::default()
                    },
                )
            })
            .collect();
        PRICE_HANDLES.with(|h| *h.borrow_mut() = price);
        // Registration builds before a poll has a row; build again now.
        PRICE_HANDLES.with(|handles| handles.borrow().iter().for_each(PollHandle::invalidate));
        request_frame();
    }

    /// The handles sit in row order and move with their symbols.
    fn price_row(handle: &PollHandle) -> Option<usize> {
        PRICE_HANDLES.with(|handles| {
            handles
                .borrow()
                .iter()
                .position(|poll| poll.index() == handle.index())
        })
    }

    fn build_price(handle: &PollHandle) -> Option<FetchSpec> {
        let row = price_row(handle)?;
        if row >= enabled_rows() {
            return None;
        }
        let symbol = SYMBOLS.with(|s| s.borrow().get(row).cloned())?;
        Some(
            FetchSpec::get(yahoo::chart_url(&symbol, period_of()))
                .headers(yahoo::HEADERS)
                .timeout(prices::FETCH_TIMEOUT),
        )
    }

    fn on_price_reply(handle: &PollHandle, response: &FetchResponse) {
        let Some(row) = price_row(handle) else {
            return;
        };
        let Some(symbol) = SYMBOLS.with(|s| s.borrow().get(row).cloned()) else {
            return;
        };
        let class = yahoo::classify(response.status);
        let chart = if class == FetchClass::Ok {
            let chart = yahoo::parse_chart(&response.json(), SystemTime::now().unix_secs);
            if chart.is_none() {
                // Schema drift on Yahoo's side: must not retry in silence.
                log_warn!(
                    "global-ticker: '{}' returned an unusable 2xx payload",
                    symbol
                );
            }
            chart
        } else {
            if class == FetchClass::Transient || class == FetchClass::Backoff {
                log_warn!(
                    "global-ticker: '{}' fetch failed (status {})",
                    symbol,
                    response.status
                );
            }
            None
        };
        let market_open = chart.as_ref().and_then(|c| c.is_market_open);
        if let Some(chart) = &chart {
            NAMES.with(|names| {
                if let Some(slot) = names.borrow_mut().get_mut(row) {
                    slot.clone_from(&chart.name);
                }
            });
            if let Some(currency) = chart.currency.clone() {
                STATES.with(|s| {
                    if let Some(model::RowState::Resolved { data }) = s.borrow_mut().get_mut(row) {
                        data.quote_currency = Some(currency);
                    }
                });
            }
        }
        let parsed = chart
            .as_ref()
            .and_then(|c| c.candles.as_ref())
            .and_then(|c| model::TickerRow::from_candles(&symbol, c));
        let has_data =
            STATES.with(|s| matches!(s.borrow().get(row), Some(model::RowState::Resolved { .. })));
        // A resolved reply with an empty window is a quiet market,
        // not an unknown symbol: wait out the normal interval.
        let empty_window = chart.is_some() && parsed.is_none();
        let transition = if empty_window && !has_data {
            Transition::NoData
        } else {
            transition::from_reply(
                class,
                parsed.is_some() || empty_window,
                has_data,
                ReferenceOutcome::Unknown,
            )
        };
        match transition {
            Transition::Store => {
                if let Some(mut row_data) = parsed {
                    row_data.set_market_open(market_open);
                    STATES.with(|s| {
                        s.borrow_mut()[row] = model::RowState::Resolved { data: row_data };
                    });
                } else {
                    // Empty window over held data: keep it, refresh the flag.
                    STATES.with(|s| {
                        if let Some(model::RowState::Resolved { data }) =
                            s.borrow_mut().get_mut(row)
                        {
                            data.set_market_open(market_open);
                        }
                    });
                }
            }
            Transition::InputError(miss) => {
                STATES.with(|s| s.borrow_mut()[row] = model::RowState::InputError { miss });
                reschedule_failure(handle, class);
            }
            Transition::NoData => {
                STATES.with(|s| {
                    s.borrow_mut()[row] = model::RowState::NoData {
                        market_closed: market_open == Some(false),
                    };
                });
            }
            Transition::Fail => {
                STATES.with(|s| s.borrow_mut()[row] = model::RowState::Failed);
                reschedule_failure(handle, class);
            }
            Transition::Keep => reschedule_failure(handle, class),
        }
        request_frame();
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn on_params_update() {
        let prev = manifest_params::Params::previous();
        let cur = manifest_params::Params::current();
        // Compare the effective lists, not the raw rows: a cosmetic edit
        // must not blank every row into Loading and refetch.
        let symbols_changed = prev.as_ref().is_none_or(|p| {
            symbols::collect_symbols(&p.symbols) != symbols::collect_symbols(&cur.symbols)
        });
        let period_changed = prev.as_ref().is_none_or(|p| p.period != cur.period);
        let name_first_changed = prev.as_ref().is_none_or(|p| p.name_first != cur.name_first);
        if !(symbols_changed || period_changed) {
            if name_first_changed {
                request_frame();
            }
            return;
        }
        let origins = if symbols_changed {
            reload_symbols()
        } else {
            [RowOrigin::Kept; symbols::MAX_SYMBOLS]
        };
        let rows = poll_rows(&origins);
        PRICE_HANDLES.with(|handles| {
            let mut handles = handles.borrow_mut();
            *handles = in_row_order(std::mem::take(&mut *handles), &rows);
        });
        if period_changed {
            STATES.with(|s| {
                for slot in s.borrow_mut().iter_mut() {
                    *slot = model::RowState::Loading;
                }
            });
        }
        let capacity = layout::capacity(widget_size());
        PRICE_HANDLES.with(|handles| {
            for (handle, origin) in handles.borrow().iter().zip(&origins) {
                if refetches_price(*origin, capacity, period_changed) {
                    handle.reset_staleness();
                    handle.set_enabled(true);
                    handle.invalidate();
                }
            }
        });
        request_frame();
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn on_system_update() {
        if system::previous().number_format() != system::current().number_format() {
            request_frame();
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn render(_delta_ms: u32) {
        let ws = widget_size();
        let stale: Vec<Option<SystemTime>> = PRICE_HANDLES.with(|h| {
            h.borrow()
                .iter()
                .map(|h| {
                    if h.is_stale() {
                        h.last_success_time()
                    } else {
                        None
                    }
                })
                .collect()
        });
        let name_first = manifest_params::Params::current().name_first;
        let node = SYMBOLS.with(|sym| {
            STATES.with(|st| {
                NAMES.with(|nm| {
                    render::view(
                        &sym.borrow(),
                        &st.borrow(),
                        &nm.borrow(),
                        &stale,
                        ws,
                        name_first,
                    )
                })
            })
        });
        let _ = render_ui(ws.width, ws.height, node);
    }
}
