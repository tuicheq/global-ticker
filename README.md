# Global Ticker — Braiins Deck widget

A Braiins Deck widget that shows up to 8 stocks, ETFs, crypto or currency pairs with price, change and a sparkline.
It is the official *Financial Ticker List* widget with its data source swapped from Braiins' Nexus backend to
Yahoo Finance, so it accepts any Yahoo Finance symbol, including European ETFs and Prague stocks that Nexus does not
know:

- `CSPX.L`, `MEUD.PA`, `EMIM.AS`, `VWCE.DE` — European ETFs (exchange suffix)
- `CEZ.PR`, `KOMB.PR`, `MONET.PR` — Prague Stock Exchange
- `AAPL`, `^GSPC` — US stocks and indexes
- `BTC` + `USD` → `BTC-USD`, `EUR` + `CZK` → `EURCZK=X` — crypto and FX pairs

Prices are shown in the instrument's trading currency, named under the symbol. Each row refreshes every 5 minutes.

On Medium and Large, the **Show name first** setting puts the instrument name in bold and the ticker with its trading currency underneath. That helps when Yahoo's ticker is a long code such as `HYPE32196-USD`. Small, Full and BMM101 keep the ticker on top.

Yahoo Finance's chart API is unofficial; it may change or throttle without notice.

## Install

Download `global-ticker.nar` from this repo. On the Deck's web page open **Display Widgets → Install Widget**, accept
the third-party notice and select the file. Change the symbols in the widget's settings. Turn on **Show name first**
if a Medium or Large widget should lead with the instrument name.

## Contents

- `global-ticker/` — the widget crate (Rust, `bmc-wasm-sdk`)
- `global-ticker.nar` — the built package, ready to upload
- `LICENSE` — GPL-3.0-or-later, inherited from [`bmc-main`](https://github.com/BraiinsForge/bmc-main)

## Rebuild

The crate only builds inside a `bmc-main` checkout. It was built against `bmc-main` commit
`2c139bdd83187d84258a2ea1d2cf51bfebb69472` (branch `bmcpkgs/stable-26.11`) with Rust 1.99.1.

```sh
git clone --branch bmcpkgs/stable-26.11 https://github.com/BraiinsForge/bmc-main.git
cd bmc-main
git lfs install --local && git lfs pull
cp -R ../global-ticker/global-ticker widgets-wasm/global-ticker
# add "global-ticker", to the `members` list in widgets-wasm/Cargo.toml
```

After editing `manifest.json` params, regenerate the typed accessors:

```sh
cargo run -p bmc-widget-codegen -- \
  --manifest widgets-wasm/global-ticker/manifest.json \
  --out widgets-wasm/global-ticker/src/manifest_params.rs
```

Check it (unit tests need Linux; clippy works on macOS):

```sh
(cd widgets-wasm && cargo clippy -p global-ticker --tests -- -D warnings)
(cd widgets-wasm && cargo test -p global-ticker)   # Linux only
```

## Package

Build the release WASM, strip it with the repo's asset tool, lay out the package and dump it with Nix
(see `docs/uploading-wasm-widgets.md` in `bmc-main`):

```sh
(cd widgets-wasm && cargo build -p global-ticker --release)
cargo build -p bmc-wasm-assets --release

W=widgets-wasm/target/wasm32-unknown-unknown/release
P=.tmp/pkg/lib/bmc-widgets/tule/global-ticker
rm -rf .tmp/pkg .tmp/stage && mkdir -p $P/bin $P/lib/wasm $P/assets .tmp/stage
target/release/bmc-wasm-assets extract --input $W/global_ticker.wasm \
  --wasm-output $P/lib/wasm/global-ticker.wasm --asset-root .tmp/stage/assets --artifact-root $W/deps
target/release/bmc-wasm-assets verify-stripped --input $P/lib/wasm/global-ticker.wasm
cp widgets-wasm/global-ticker/manifest.json $P/
cp widgets-wasm/global-ticker/assets/icon.svg $P/assets/
sed -e 's/@name@/global-ticker/g' -e 's/@protocolMajor@/0/g' \
  bmc-upgrade/assets/wasm-widget-wrapper.sh > $P/bin/global-ticker
chmod 755 $P/bin/global-ticker
nix-store --dump .tmp/pkg > global-ticker.nar
```

`@protocolMajor@` is the WASM protocol major from `bmc-wasm-runtime/protocol/src/version.rs` (`0` for 26.x). To
update an installed widget, keep the manifest's `uid` and raise its `version`.
