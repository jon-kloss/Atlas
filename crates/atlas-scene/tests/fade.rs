//! Cross-fades between levels of detail (SDD 4.2, #112) over the
//! 1,000,000-building city, with synthetic time: fades start, end after
//! 200 ms, turn back from where they are, never break the caps, and leave
//! the target cut and its hysteresis exactly as without fades.

mod common;

use atlas_scene::{
    BatchFade, BatchKind, Caps, DEFAULT_FRAMES, FADE_RESERVE, FADE_WAIT_MS, FadeReserve, LodParams,
    SceneData, Selection, poses, select, select_faded,
};
use common::{Cam, centre, million};
use glam::DVec2;

/// 60 frames a second.
const FRAME_MS: f64 = 1000.0 / 60.0;

/// Checks one faded selection: caps, the batches against the stats, and
/// every fade drawn on both sides.
fn check(scene: &SceneData, caps: Caps, s: &Selection, what: &str) {
    let st = &s.stats;
    assert!(st.instances <= caps.instances, "{what}: {st:?}");
    assert!(st.draw_calls <= caps.draw_calls, "{what}: {st:?}");
    assert_eq!(
        st.draw_calls as usize,
        1 + s.plates.len() + s.batches.len(),
        "{what}"
    );
    let drawn: u32 = s.batches.iter().map(|b| b.range.len()).sum();
    assert_eq!(drawn, st.instances, "{what}");
    let out: u32 = s
        .batches
        .iter()
        .filter(|b| matches!(b.fade, BatchFade::Out(_)))
        .map(|b| b.range.len())
        .sum();
    assert_eq!(out, st.fade_instances, "{what}");
    assert_eq!(st.fades as usize, s.fades.len(), "{what}");
    for b in &s.plates {
        assert_eq!(b.fade, BatchFade::Solid, "{what}: plates never fade");
    }
    for b in &s.batches {
        // Ranges are chunk-local (#102).
        let k = match b.kind {
            BatchKind::Buildings(_) => 3,
            BatchKind::ModuleBlocks => 0,
            BatchKind::DistrictBlocks => 1,
            BatchKind::RegionBlocks => 2,
            _ => panic!("{what}: plate kind among batches"),
        };
        let len = if b.chunk == atlas_scene::TOP_CHUNK {
            scene.top.records(k).len()
        } else {
            let c = &scene.chunks[scene.chunk_index(b.chunk).unwrap()];
            match b.kind {
                BatchKind::Buildings(shape) => c.buildings[shape.index()].len(),
                BatchKind::ModuleBlocks => c.module_blocks.len(),
                BatchKind::DistrictBlocks => c.district_blocks.len(),
                _ => c.region_blocks.len(),
            }
        };
        assert!(!b.range.is_empty() && b.range.end as usize <= len, "{what}");
    }
    // Each fade's new form is in the target cut, and its old form is not
    // the same picture.
    for f in &s.fades {
        assert!(!f.out.is_empty() && !f.inc.is_empty(), "{what}");
        for i in &f.inc {
            assert!(s.cut.contains(i), "{what}: incoming tile not in the cut");
        }
        assert_ne!(f.out, f.inc, "{what}");
    }
}

fn zoom_cam(city: &common::Built, distance: f64) -> Cam {
    Cam::new(centre(city.extent), distance, 0.4, 40f64.to_radians())
}

/// Zooms in from `from` to `to` over `frames` frames, then holds still.
/// Returns every selection with its clock time.
fn fly(
    city: &common::Built,
    lod: &LodParams,
    caps: Caps,
    from: f64,
    to: f64,
    frames: u32,
    hold: u32,
) -> Vec<(f64, Selection)> {
    let scene = &city.scene;
    let mut prev: Option<Selection> = None;
    let mut out = Vec::new();
    for i in 0..frames + hold {
        let k = f64::from(i.min(frames)) / f64::from(frames);
        let d = from * (to / from).powf(k);
        let now = f64::from(i) * FRAME_MS;
        let s = select_faded(
            scene,
            &zoom_cam(city, d).view(),
            caps,
            lod,
            prev.as_ref(),
            now,
        );
        check(scene, caps, &s, &format!("frame {i} at {d:.0}"));
        prev = Some(s.clone());
        out.push((now, s));
    }
    out
}

#[test]
fn zooming_in_fades_and_settles_within_200_ms() {
    let city = million();
    let lod = LodParams::default();
    let caps = Caps::default();
    let run = fly(city, &lod, caps, 20_000.0, 300.0, 90, 30);
    let started: u32 = run.iter().map(|(_, s)| s.stats.fades_started).sum();
    assert!(started > 0, "no fade started while zooming in");
    let with_both = run
        .iter()
        .filter(|(_, s)| {
            s.batches
                .iter()
                .any(|b| matches!(b.fade, BatchFade::Out(_)))
                && s.batches.iter().any(|b| matches!(b.fade, BatchFade::In(_)))
        })
        .count();
    assert!(with_both > 0, "no frame drew both forms");
    // Every fade lasts 200 ms within one frame.
    for (now, s) in &run {
        for f in &s.fades {
            assert!(f.start_ms <= *now && *now < f.end_ms(lod.fade_ms), "{f:?}");
        }
    }
    // Held still: the last change is at most 200 ms (13 frames) before the
    // hold ends settled, and the last frames draw no fade.
    let (_, last) = run.last().unwrap();
    assert!(last.fades.is_empty(), "still fading: {:?}", last.stats);
    assert!(
        last.batches.iter().all(|b| b.fade == BatchFade::Solid),
        "settled frame draws fade batches"
    );
    let popped: u32 = run.iter().map(|(_, s)| s.stats.popped).sum();
    println!("zoom in: {started} fades started, {popped} popped");
}

/// Decision 0035: with fades on, the target cut is the one `select`
/// chooses against the caps less the fade reserve, so the steady scene
/// never uses the reserve and the fades get it.
#[test]
fn the_target_cut_is_select_less_the_fade_reserve() {
    let city = million();
    let scene = &city.scene;
    let lod = LodParams::default();
    let caps = Caps::default();
    let steady = Caps {
        instances: caps.instances - FADE_RESERVE.instances,
        draw_calls: caps.draw_calls - FADE_RESERVE.draw_calls,
    };
    let path = poses(city.extent, 1200);
    let mut prev_f: Option<Selection> = None;
    let mut prev_p: Option<Selection> = None;
    let mut peak = 0;
    for (i, p) in path.iter().enumerate() {
        let view = Cam::new(DVec2::from(p.target), p.distance, p.heading, p.tilt).view();
        let f = select_faded(
            scene,
            &view,
            caps,
            &lod,
            prev_f.as_ref(),
            i as f64 * FRAME_MS,
        );
        let plain = select(scene, &view, steady, &lod, prev_p.as_ref());
        if f.held.is_empty() {
            assert_eq!(f.cut, plain.cut, "frame {i}");
        }
        for n in 0..scene.tiles.len() as u32 {
            assert_eq!(f.level(n), plain.level(n), "frame {i} tile {n}");
        }
        // The target leaves the reserve free; fades and changes waiting
        // for room (drawing their old form) may use it, within the caps.
        let target = plain.stats.instances;
        assert!(target <= steady.instances, "frame {i}: {target}");
        if f.held.is_empty() {
            assert_eq!(f.stats.instances - f.stats.fade_instances, target);
        }
        assert!(f.stats.instances <= caps.instances, "frame {i}");
        peak = peak.max(target);
        prev_f = Some(f);
        prev_p = Some(plain);
    }
    // The reserve binds: the path fills the steady share.
    assert!(peak > steady.instances * 9 / 10, "peak {peak}");
}

/// With fades off (reduced motion) nothing is kept back: the steady scene
/// uses the whole caps.
#[test]
fn without_fades_the_whole_cap_is_used() {
    let city = million();
    let scene = &city.scene;
    let caps = Caps::default();
    let lod = LodParams {
        fade_ms: 0.0,
        ..LodParams::default()
    };
    let mut prev: Option<Selection> = None;
    let mut peak = 0;
    for (i, p) in poses(city.extent, 600).iter().enumerate() {
        let view = Cam::new(DVec2::from(p.target), p.distance, p.heading, p.tilt).view();
        let s = select_faded(scene, &view, caps, &lod, prev.as_ref(), i as f64 * FRAME_MS);
        peak = peak.max(s.stats.instances);
        prev = Some(s);
    }
    assert!(
        peak > caps.instances - FADE_RESERVE.instances,
        "peak {peak}: the reserve was kept with fades off"
    );
}

#[test]
fn reduced_motion_cuts() {
    let city = million();
    let lod = LodParams {
        fade_ms: 0.0,
        ..LodParams::default()
    };
    let run = fly(city, &lod, Caps::default(), 20_000.0, 300.0, 60, 0);
    for (_, s) in &run {
        assert!(s.fades.is_empty());
        assert_eq!(s.stats.popped, 0);
        assert!(s.batches.iter().all(|b| b.fade == BatchFade::Solid));
    }
}

/// Finds a distance where one small step changes the target, and returns
/// the selections before and after.
fn a_change(city: &common::Built, lod: &LodParams) -> (f64, f64) {
    let scene = &city.scene;
    let caps = Caps::default();
    let mut d = 6_000.0;
    while d > 50.0 {
        let a = select(scene, &zoom_cam(city, d).view(), caps, lod, None);
        let near = d * 0.9;
        let b = select(scene, &zoom_cam(city, near).view(), caps, lod, Some(&a));
        let f = select_faded(
            scene,
            &zoom_cam(city, near).view(),
            caps,
            lod,
            Some(&a),
            0.0,
        );
        if a.cut != b.cut && f.stats.fades_started > 0 && !b.stats.capped {
            return (d, near);
        }
        d *= 0.93;
    }
    panic!("no fading change found");
}

#[test]
fn a_fade_runs_200_ms_then_stops() {
    let city = million();
    let scene = &city.scene;
    let lod = LodParams::default();
    let caps = Caps::default();
    let (d0, d1) = a_change(city, &lod);
    let a = select(scene, &zoom_cam(city, d0).view(), caps, &lod, None);
    let view = zoom_cam(city, d1).view();
    let start = 1_000.0;
    let mut s = select_faded(scene, &view, caps, &lod, Some(&a), start);
    assert!(s.stats.fades_started > 0);
    let node = s.fades[0].node;
    let mut last_t = 0.0;
    let mut now = start;
    loop {
        now += FRAME_MS;
        s = select_faded(scene, &view, caps, &lod, Some(&s), now);
        check(scene, caps, &s, &format!("at {now}"));
        let Some(f) = s.fades.iter().find(|f| f.node == node) else {
            break;
        };
        let t = f.progress(now, lod.fade_ms);
        assert!(t > last_t);
        last_t = t;
        assert_eq!(s.stats.fades_started, 0, "nothing new on a still camera");
    }
    assert!(
        now >= start + lod.fade_ms,
        "ended early, at {}",
        now - start
    );
    assert!(
        now < start + lod.fade_ms + FRAME_MS,
        "ran on, to {}",
        now - start
    );
}

#[test]
fn a_fade_that_turns_back_runs_backwards_from_where_it_is() {
    let city = million();
    let scene = &city.scene;
    let lod = LodParams::default();
    let caps = Caps::default();
    let (d0, d1) = a_change(city, &lod);
    let v0 = zoom_cam(city, d0).view();
    let v1 = zoom_cam(city, d1).view();
    let a = select(scene, &v0, caps, &lod, None);
    let s1 = select_faded(scene, &v1, caps, &lod, Some(&a), 0.0);
    let f1 = s1.fades.iter().find(|f| f.start_ms == 0.0).unwrap().clone();
    // 60 ms later, back to where it was (far enough out to leave the
    // hysteresis band).
    let back = zoom_cam(city, d0 * 1.2).view();
    let s2 = select_faded(scene, &back, caps, &lod, Some(&s1), 60.0);
    let f2 = s2
        .fades
        .iter()
        .find(|f| f.node == f1.node)
        .expect("the fade keeps running");
    assert_eq!(f2.out, f1.inc, "the new form now fades out");
    assert_eq!(f2.inc, f1.out, "the old form now fades in");
    let t = f2.progress(60.0, lod.fade_ms);
    assert!((t - 0.7).abs() < 1e-9, "progress {t}, want 1 - 0.3");
    assert_eq!(s2.stats.fades_started, 0);
}

#[test]
fn tight_caps_pop_instead_of_breaking() {
    let city = million();
    let lod = LodParams::default();
    for caps in [
        Caps {
            instances: 600,
            draw_calls: 30,
        },
        Caps {
            instances: 4_000,
            draw_calls: 12,
        },
    ] {
        let run = fly(city, &lod, caps, 20_000.0, 80.0, 60, 0);
        let popped: u32 = run.iter().map(|(_, s)| s.stats.popped).sum();
        let started: u32 = run.iter().map(|(_, s)| s.stats.fades_started).sum();
        println!("caps {caps:?}: {started} faded, {popped} popped");
    }
}

#[test]
fn faded_selection_is_deterministic() {
    let city = million();
    let lod = LodParams::default();
    let a = fly(city, &lod, Caps::default(), 9_000.0, 200.0, 40, 5);
    let b = fly(city, &lod, Caps::default(), 9_000.0, 200.0, 40, 5);
    for ((_, x), (_, y)) in a.iter().zip(&b) {
        assert_eq!(x, y);
    }
}

/// The acceptance run: the scripted path at 60 frames a second with fades.
/// Instances and draw calls are asserted in every frame, fades included,
/// and the share of changes that popped because of the caps is printed for
/// the pull request.
#[test]
fn scripted_path_with_fades_stays_within_caps() {
    scripted_path(million());
    // The 2D map too: `path_counts` asserts the caps in every frame.
    let c = path_counts(million(), Caps::default(), &LodParams::default(), true);
    println!(
        "2D scripted path with fades: {} faded, {} popped",
        c.started, c.popped
    );
    assert!(c.started > 0);
    for buildings in [20_000, 200_000] {
        scripted_path(&common::build(
            buildings,
            atlas_layout::SyntheticParams::default().seed,
        ));
    }
}

fn scripted_path(city: &common::Built) {
    let scene = &city.scene;
    let caps = Caps::default();
    let lod = LodParams::default();
    let path = poses(city.extent, DEFAULT_FRAMES);
    let mut prev: Option<Selection> = None;
    // By direction: [zooming in, zooming out or level].
    let (mut started, mut popped) = ([0u64; 2], [0u64; 2]);
    let mut replaced = 0u64;
    let (mut max_i, mut max_d, mut fading_frames) = (0, 0, 0);
    let mut buildings = 0u64;
    let (mut total_ms, mut max_ms) = (0.0f64, 0.0f64);
    for (i, p) in path.iter().enumerate() {
        let view = Cam::new(DVec2::from(p.target), p.distance, p.heading, p.tilt).view();
        let clock = std::time::Instant::now();
        let s = select_faded(scene, &view, caps, &lod, prev.as_ref(), i as f64 * FRAME_MS);
        let ms = clock.elapsed().as_secs_f64() * 1e3;
        total_ms += ms;
        max_ms = max_ms.max(ms);
        check(scene, caps, &s, &format!("frame {i}"));
        let dir = usize::from(i == 0 || p.distance >= path[i - 1].distance);
        started[dir] += u64::from(s.stats.fades_started);
        popped[dir] += u64::from(s.stats.popped);
        replaced += u64::from(s.stats.fades_replaced);
        max_i = max_i.max(s.stats.instances);
        max_d = max_d.max(s.stats.draw_calls);
        fading_frames += usize::from(s.stats.fades > 0);
        buildings += u64::from(s.stats.buildings);
        prev = Some(s);
    }
    // A running fade cut short by the caps counts as popped too.
    let share = |d: usize| 100.0 * popped[d] as f64 / (started[d] + popped[d]).max(1) as f64;
    let all = 100.0 * (popped[0] + popped[1]) as f64
        / (started[0] + started[1] + popped[0] + popped[1]).max(1) as f64;
    println!(
        "scripted path with fades, {} buildings, {} frames: popped by the caps {all:.1}% \
         (zooming in {:.1}%: {} faded, {} popped; zooming out or level {:.1}%: {} faded, {} popped), \
         {replaced} replaced, {fading_frames} frames fading, peak {max_i} instances, \
         peak {max_d} draw calls, mean {:.0} buildings, selection mean {:.3} ms, max {max_ms:.3} ms",
        scene.building_count(),
        path.len(),
        share(0),
        started[0],
        popped[0],
        share(1),
        started[1],
        popped[1],
        buildings as f64 / path.len() as f64,
        total_ms / path.len() as f64,
    );
    assert!(started[0] + started[1] > 0);
}

/// What one run over the scripted path counted.
struct PathCounts {
    /// Changes that faded.
    started: u64,
    /// Changes that cut.
    popped: u64,
    /// For each change that faded, how long it waited for room, ms.
    waits: Vec<f64>,
    /// Mean and max selection time, ms.
    mean_ms: f64,
    max_ms: f64,
}

impl PathCounts {
    fn share(&self) -> f64 {
        self.popped as f64 / (self.started + self.popped).max(1) as f64
    }

    /// The `q` quantile and the max of the waits, ms.
    fn wait(&self, q: f64) -> (f64, f64) {
        let mut w = self.waits.clone();
        w.sort_by(f64::total_cmp);
        let at = |i: usize| w.get(i).copied().unwrap_or(0.0);
        let i = ((w.len() as f64 * q).ceil() as usize).saturating_sub(1);
        (at(i), w.last().copied().unwrap_or(0.0))
    }
}

/// Runs the scripted path at 60 frames a second, in 3D or in the 2D map,
/// with the caps asserted in every frame.
fn path_counts(city: &common::Built, caps: Caps, lod: &LodParams, flat: bool) -> PathCounts {
    let scene = &city.scene;
    let path = poses(city.extent, DEFAULT_FRAMES);
    let mut prev: Option<Selection> = None;
    let mut c = PathCounts {
        started: 0,
        popped: 0,
        waits: Vec::new(),
        mean_ms: 0.0,
        max_ms: 0.0,
    };
    for (i, p) in path.iter().enumerate() {
        let cam = Cam::new(DVec2::from(p.target), p.distance, p.heading, p.tilt);
        let view = if flat { cam.view_2d() } else { cam.view() };
        let now = i as f64 * FRAME_MS;
        let clock = std::time::Instant::now();
        let s = select_faded(scene, &view, caps, lod, prev.as_ref(), now);
        let ms = clock.elapsed().as_secs_f64() * 1e3;
        c.mean_ms += ms;
        c.max_ms = c.max_ms.max(ms);
        check(scene, caps, &s, &format!("frame {i}"));
        for h in &s.held {
            assert!(
                now - h.asked_ms < lod.fade_wait_ms,
                "frame {i}: held too long"
            );
        }
        c.started += u64::from(s.stats.fades_started);
        c.popped += u64::from(s.stats.popped);
        let new = s.fades.iter().filter(|f| f.start_ms == now);
        c.waits.extend(new.map(|f| f.start_ms - f.asked_ms));
        prev = Some(s);
    }
    c.mean_ms /= path.len() as f64;
    c
}

fn list<T: std::str::FromStr>(var: &str, default: Vec<T>) -> Vec<T>
where
    T::Err: std::fmt::Debug,
{
    std::env::var(var)
        .ok()
        .map(|v| v.split(',').map(|x| x.parse().unwrap()).collect())
        .unwrap_or(default)
}

/// Decision 0035: the popped share over the scripted path against the size
/// of the fade reserve and the longest wait for room, 3D and 2D, at
/// 1,000,000 buildings, with the p95 and max wait of the changes that
/// faded and the mean and max selection time. Prints the table for the
/// pull request. Comma-separated lists to try: `ATLAS_RESERVE_DRAW_CAPS`
/// (default 200), `ATLAS_RESERVE_INSTANCES` (default 0 to 600 in steps of
/// 100), `ATLAS_RESERVE_DRAWS` (default the reserve in force) and
/// `ATLAS_RESERVE_WAITS`, ms (default 0 and the wait in force).
#[test]
#[ignore = "measurement: run with --release --ignored --nocapture"]
fn fade_reserve_curve() {
    let city = million();
    let draw_caps: Vec<u32> = list("ATLAS_RESERVE_DRAW_CAPS", vec![200]);
    let instances: Vec<u32> = list(
        "ATLAS_RESERVE_INSTANCES",
        vec![0, 100, 200, 300, 400, 500, 600],
    );
    let draws: Vec<u32> = list("ATLAS_RESERVE_DRAWS", vec![FADE_RESERVE.draw_calls]);
    let waits: Vec<f64> = list("ATLAS_RESERVE_WAITS", vec![0.0, FADE_WAIT_MS]);
    println!(
        "| draw cap | reserve (instances, draws) | wait ms | 3D popped share | 2D popped share \
         | 3D wait p95 / max ms | 2D wait p95 / max ms | 3D select mean / max ms \
         | 2D select mean / max ms |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    for &d in &draw_caps {
        let caps = Caps {
            instances: 4_000,
            draw_calls: d,
        };
        for &ri in &instances {
            for &rd in &draws {
                for &w in &waits {
                    let lod = LodParams {
                        fade_reserve: FadeReserve {
                            instances: ri,
                            draw_calls: rd,
                        },
                        fade_wait_ms: w,
                        ..LodParams::default()
                    };
                    let runs = [false, true].map(|flat| path_counts(city, caps, &lod, flat));
                    let mut row = format!("| {d} | {ri}, {rd} | {w:.0} |");
                    for c in &runs {
                        row += &format!(
                            " {:.3} ({} of {}) |",
                            c.share(),
                            c.popped,
                            c.started + c.popped
                        );
                    }
                    for c in &runs {
                        let (p95, max) = c.wait(0.95);
                        row += &format!(" {p95:.0} / {max:.0} |");
                    }
                    for c in &runs {
                        row += &format!(" {:.3} / {:.3} |", c.mean_ms, c.max_ms);
                    }
                    println!("{row}");
                }
            }
        }
    }
}

/// `select` is `select_faded` with no fades: the same batches, plates and
/// cut over the path, with the previous frame fed back.
#[test]
fn select_faded_without_fades_is_select() {
    let city = million();
    let scene = &city.scene;
    let caps = Caps::default();
    let lod = LodParams {
        fade_ms: 0.0,
        ..LodParams::default()
    };
    let mut prev: Option<Selection> = None;
    for (i, p) in poses(city.extent, 900).iter().enumerate() {
        let view = Cam::new(DVec2::from(p.target), p.distance, p.heading, p.tilt).view();
        let a = select(scene, &view, caps, &LodParams::default(), prev.as_ref());
        let b = select_faded(scene, &view, caps, &lod, prev.as_ref(), i as f64 * FRAME_MS);
        assert_eq!(a, b, "frame {i}");
        assert!(a.fades.is_empty());
        prev = Some(a);
    }
}
