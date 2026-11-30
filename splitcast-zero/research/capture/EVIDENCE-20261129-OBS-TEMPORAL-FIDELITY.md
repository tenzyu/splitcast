# OBS cross-backend diagnostic: temporal fidelity, 2026-11-29

Status: local operator recordings; not a matched Splitcast experiment, not physical acceptance. See [prior OBS note](EVIDENCE-20261129-OBS-GL-PACING.md) and [research contract](RESEARCH-CONTRACT.md). Preserve timestamp-first order and A/B alternatives.

## Verified observations

Two operator-identified recordings from sender 1.5.5 / nixfiles 01cd78b, first independent 60Hz then 120Hz acquisition, OBS 32.1.2, 1366x768 game capture -> 1600x900 canvas/output, H.264 High 4.2, 60fps. Operator reports local gameplay satisfactory but recorded motion uneven on a phone; Twitch playback not tested. FFmpeg decode and PTS analysis: 60Hz recording 7884 frames, one 33ms interval, remaining 16/17ms; 120Hz 8710 frames, all 16/17ms. Matroska uses millisecond timebase.

For moving gameplay, compare frame index ranges [1200,7200) and [2100,8100) respectively (100s each, not aligned game time, not randomized or thermally matched):

| Acquisition | Near-repeat (gray ROI MAD < 0.1) | Adjacent decoded full-frame MD5 match |
| --- | ---: | ---: |
| 60Hz | 49/6000 (0.82%) | 12/6000 (0.20%) |
| 120Hz | 593/6000 (9.88%) | 173/6000 (2.88%) |

Near-repeat method: decode passthrough, area scale 400x225 then gray, adjacent absolute difference, ROI rows [12,208), cols [15,385); count mean < 0.1 on 8-bit scale. It is a content-change proxy, not source frame identity or direct proof of capture failures. MD5 equality proves identical decoded pixels, not identical acquisition IDs. In 120Hz recording, near-repeat rate peaks at 27.67% in two adjacent 5s bins. 120Hz therefore fails as an observed operational improvement; causal isolation still open (game swap cadence, heat, GPU contention, ownership/sync and OBS statistics). Do not extrapolate to Splitcast or claim oversampling universally harms.

An earlier independent 60Hz, 900p60 recording (OBS auto Level 4.0, later corrected to 4.2) reported rendering lag 1/3547 and encoding lag 1/3545. That is not the OBS stats of the two later runs. H.264 Level 4.0 is insufficient for 1600x900@60 macroblock processing rate; 4.2 was then verified in both later files. A conforming CFR bitstream does not establish fresh content cadence.

Color screenshot experiment: internal game sRGB F12 and OBS Bicubic effect screenshot approximately agree; unfiltered source screenshot RGB 25 -> 88, matching extra sRGB OETF. Actual filtered/unfiltered encoded output equivalence is open. Keep successful filter path; no color management or monitor changes implied. Panel/EDID is separate from game capture. VAAPI reports H.264 High EncSlice/EncSliceLP and HEVC Main/Main10 EncSlice; low-power mode performance not validated.

## Transferable mechanism and next test

Upstream vkcapture utils.h uses CLOCK_MONOTONIC_RAW; OBS 32.1.2 libobs/util/platform-nix.c uses CLOCK_MONOTONIC, and obs_get_video_frame_time() / obs_get_frame_interval_ns() expose scheduled video clock. Equal nominal rates do not synchronize phase or clock correction. Existing swap-driven gate is independent. A candidate [nixfiles PR #129](https://github.com/tenzyu/nixfiles/pull/129) proposes opt-in phase alignment using the existing activation message, with configurable lead, retaining independent 60Hz. This is an unbuilt candidate, not proof of timing improvement or of GPU completion. No ownership/fence guarantee; actual presentation and game state time remain distinct.

For Splitcast, measure source presentation, request/ready, identity, PTS/DTS, freshness and temporal uniformity separately. Keep ext-image-copy-capture timestamp collision investigation first. Consumer phase and clock-domain semantics are relevant hypotheses, not an instruction to replace the existing scheduler or to change Jay. No new transport, host change, merge, or acceptance claim. Retain 180s matched warmed OFF/ON/OFF, privacy, DSO, gameplay, audio, thermal and production gates. Raw recordings/screenshots stay private in Library.
