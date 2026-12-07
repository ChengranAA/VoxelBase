# Screenshots for the user manual

`docs/manual/README.md` (the user manual, in Chinese) shows each step with a
screenshot taken from the real app. `vb.py` drives one app at a time from
the shell through `voxelbase ctl` (a background window: on macOS just off
the screen's edge; on Linux an X11 session), so a person or an agent can
walk through a feature and look at each step:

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
`docs/manual/img/`. All of them show real data (OpenNeuro ds001168, 7T):

- `target/real-bids` with the GLM z map from `target/real-variants`
  (`derivatives/glm/...`) and the automatic rims from
  `tools/real-data/fetch_ds001168.sh`. The run is resting state, so there
  is no `events.tsv`.
- Cortical layers and DEPTH: sub-01's T1w with a rim made from the same
  scan's T1 map (cleaner than the autorim) and the z map on top:

  ```sh
  A=target/real-bids/sub-01/ses-1/anat
  python3 tools/manual/t1map_rim.py $A/sub-01_ses-1_T1map.nii.gz \
      $A/sub-01_ses-1_inv-2_mp2rage.nii.gz target/manual-data/sub-01_ses-1_desc-rim_dseg.nii.gz
  ```

- 3D, FreeSurfer route and the IMAGE-route LEVEL / GLASS pictures: AOMIC
  PIOP1 (OpenNeuro ds002785, CC0) sub-0001, from
  `tools/real-data/fetch_aomic_fs.sh` (target/real-fs; its `brain.mgz`
  for LEVEL / GLASS).
- The mesh opened on its own: the outside of WM + GM of that rim,
  `cargo run --release -p vb-mesh --example labels_obj -- target/manual-data/sub-01_ses-1_desc-rim_dseg.nii.gz target/manual-data/sub-01_ses-1_pial.obj 2 3`.
