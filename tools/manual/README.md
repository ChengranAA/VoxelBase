# Screenshots for the user manual

`docs/manual/README.md` (the user manual, in Chinese) shows each step with a
screenshot taken from the real app under Xvfb. `vb.py` drives one app at a
time from the shell, so a person or an agent can walk through a feature and
look at each step:

```sh
cargo build --release -p vb-app
tools/real-data/fetch_ds001168.sh        # the 7T data (target/real-bids)
V=tools/manual/vb.py
$V start s1 1440x900 target/real-bids    # a fresh settings folder per name
$V ids                                   # buttons on screen, by probe id
$V click page-11; $V key grave; $V drag 400,300 520,330
$V shot /tmp/shots/layers.png            # PNG of the window
$V stop
```

The manual's pictures were cropped and saved as WebP (quality 80) into
`docs/manual/img/`. Data used: `target/real-bids` plus the anatomical rim
and the GLM z map from `target/real-variants`, a block-design
`events.tsv` for the BOLD run, and the synthetic phantom
(`cargo run -p vb-core --example write_phantom`) for the cortical layers.
