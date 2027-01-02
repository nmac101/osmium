//! Headless tools (formerly `osmium-view`), no window opened:
//!   osmium --frame <map.osu> <time_ms> <out.ppm> [w h]      (unskinned frame dump)
//!   osmium --skinned <install-dir> <map.osu> <time_ms> <out.ppm> [w h]   (real sprites from the install; out.ppm is gitignored; OSM_SKIN=<dir> = a user skin folder)
//!   osmium --menu <install-dir> <out.ppm> [w h] [ms]   (title screen / menu frame, simulated mouse activity)
//!   osmium --video <install-dir> <map.osu> <out.mp4> [w h fps]   (perfect play + map audio + hitsounds via ffmpeg)
use osm_render::{to_ppm, Scene};

fn load(p: &str) -> osm_beatmap::Beatmap {
    osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(p).expect("read map")))
}

fn video(a: &[String]) {
    use osm_assets::{Resources, SkinLookup};
    use std::io::Write;
    let _inst = std::path::Path::new(&a[1]);
    let res: Vec<Resources> = osm_assets::builtin();
    let builtin: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &builtin,
        hires: true,
    };
    let sprites = osm_render::skinned::Sprites::load(&skin).expect("default sprites");
    let n = |i: usize, d: usize| a.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let (w, h, fps) = (n(4, 1280), n(5, 720), n(6, 60));
    let bm = load(&a[2]);
    let scene = Scene::new(&bm, 0);
    let first = bm.hit_objects.first().map_or(0, |o| o.time);
    let last = bm
        .hit_objects
        .iter()
        .map(|o| match o.kind {
            osm_beatmap::Kind::Spinner { end_time } => end_time.max(o.time),
            _ => o.time,
        })
        .max()
        .unwrap_or(0);
    // shortcut: end of a trailing slider is not included, +4 s tail covers typical maps
    let (start, end) = ((first - 2000).max(0), last + 4000);
    let audio = std::path::Path::new(&a[2])
        .parent()
        .unwrap()
        .join(bm.general.get("AudioFilename").expect("AudioFilename"));
    // hitsounds: scheduled from the judge's events, mixed to raw PCM starting at `start`, then amix-ed with the music
    let bank = osm_audio::Bank::new(std::path::Path::new(&a[2]).parent(), None, &builtin);
    let pcm = osm_audio::render(
        &osm_audio::schedule(&bm, scene.judged(), &bank),
        start as f64,
        end as f64,
    );
    let hs_path = std::env::temp_dir().join(format!("osm-hitsounds-{}.f32le", std::process::id()));
    osm_audio::write_f32le(&hs_path, &pcm).expect("write hitsounds");
    let mut ff = osm_assets::command("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-s",
            &format!("{w}x{h}"),
            "-r",
            &fps.to_string(),
            "-i",
            "-",
        ])
        .args(["-ss", &format!("{:.3}", start as f64 / 1000.0), "-i"])
        .arg(audio)
        .args(["-f", "f32le", "-ar", "44100", "-ac", "2", "-i"])
        .arg(&hs_path)
        .args([
            "-filter_complex",
            "[1:a][2:a]amix=inputs=2:normalize=0:duration=first[a]",
            "-map",
            "0:v",
            "-map",
            "[a]",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "18",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(&a[3])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("spawn ffmpeg");
    let mut sink = ff.stdin.take().unwrap();
    let total = ((end - start) as usize * fps / 1000).max(1);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    for chunk in (0..total).collect::<Vec<_>>().chunks(threads * 2) {
        let frames: Vec<Vec<u8>> = std::thread::scope(|sc| {
            let hs: Vec<_> = chunk
                .chunks(2)
                .map(|c| {
                    let (scene, sprites) = (&scene, &sprites);
                    sc.spawn(move || {
                        c.iter()
                            .map(|&i| {
                                let buf = scene.render_skinned(
                                    start + (i * 1000 / fps) as i32,
                                    w,
                                    h,
                                    sprites,
                                );
                                buf.iter()
                                    .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
                                    .collect::<Vec<u8>>()
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            hs.into_iter().flat_map(|j| j.join().unwrap()).collect()
        });
        for f in frames {
            sink.write_all(&f).expect("ffmpeg pipe")
        }
        eprint!("\r{}/{total}", chunk.last().unwrap() + 1);
    }
    drop(sink);
    assert!(ff.wait().unwrap().success(), "ffmpeg failed");
    let _ = std::fs::remove_file(hs_path);
}

/// `a`: the arguments, starting with the mode flag.
pub fn run(a: &[String]) {
    if a.first().map(String::as_str) == Some("--video") {
        return video(a);
    }
    if a.first().map(String::as_str) == Some("--menu") {
        use osm_assets::{Resources, SkinLookup};
        use osm_render::menu::{self, Menu, MenuSprites};
        let inst = std::path::Path::new(&a[1]);
        let res: Vec<Resources> = osm_assets::builtin();
        let builtin: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &builtin,
            hires: true,
        };
        let sprites = osm_render::skinned::Sprites::load(&skin).expect("sprites");
        let n = |i: usize, d: usize| a.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
        let (w, h, at) = (n(3, 1280), n(4, 720), n(5, 9000));
        let maps = menu::scan_maps(&inst);
        let track = maps.first().and_then(|e| menu::load_track(&e.path));
        let mut m = Menu::new(
            MenuSprites::load(&skin, &builtin, 4).expect("menu sprites"),
            0.0,
        );
        let mut t = 0.0;
        while t < at as f64 {
            // the mouse wiggles during the first 1.5 s (wakes the menu), then rests
            let mouse = if t < 1500.0 {
                (
                    w as f32 / 2.0 + (t as f32 * 0.5).sin() * 40.0,
                    h as f32 / 2.0 + 120.0,
                )
            } else {
                (w as f32 * 0.8, h as f32 * 0.7)
            };
            let song = track.as_ref().map_or(0.0, |tr| tr.preview_ms + t);
            m.update(
                t,
                mouse,
                0,
                &[],
                (w, h),
                &menu::Audio {
                    track: track.as_ref(),
                    song_ms: song,
                    playing: track.is_some(),
                    level: 1.0,
                },
                false,
            );
            t += 16.6;
        }
        std::fs::write(&a[2], to_ppm(&m.render(t, (w, h), &sprites), w, h)).expect("write");
        return;
    }
    if a.first().map(String::as_str) == Some("--skinned") {
        use osm_assets::{Resources, SkinLookup};
        let _inst = std::path::Path::new(&a[1]);
        let res: Vec<Resources> = osm_assets::builtin();
        let builtin: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: std::env::var_os("OSM_SKIN").map(Into::into),
            builtin: &builtin,
            hires: true,
        };
        let sprites = osm_render::skinned::Sprites::load(&skin).expect("default sprites");
        let (w, h) = (
            a.get(5).and_then(|s| s.parse().ok()).unwrap_or(1280),
            a.get(6).and_then(|s| s.parse().ok()).unwrap_or(720),
        );
        let mods: i32 = std::env::var("OSM_MODS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0); // mod bitmask, e.g. 2048 = Auto
        let bm = osm_beatmap::parse_mods(
            &osm_beatmap::decode(&std::fs::read(&a[2]).expect("read map")),
            mods & 0x10 != 0,
        );
        // OSM_REPLAY=<file.osr>: play that replay (its mods win unless OSM_MODS is set); otherwise perfect play
        let mut scene = match std::env::var("OSM_REPLAY") {
            Ok(p) => {
                let r = osm_db::replay::parse_replay(&std::fs::read(p).expect("read replay"))
                    .expect("parse replay");
                let mods = if std::env::var("OSM_MODS").is_ok() {
                    mods
                } else {
                    r.score.mods
                };
                let mut t = 0i64;
                let inputs: Vec<_> = r
                    .frames
                    .iter()
                    .map(|f| {
                        t += f.dt;
                        osm_beatmap::judge::Input {
                            t: t as i32,
                            x: f.x,
                            y: f.y,
                            keys: f.keys & 15,
                        }
                    })
                    .collect();
                Scene::with_replay(
                    &bm,
                    mods,
                    &inputs,
                    osm_beatmap::judge::Opts {
                        version: r.score.version,
                        ..Default::default()
                    },
                )
            }
            Err(_) => Scene::new(&bm, mods),
        };
        // a lazer skin layout's text items (player "osmium"; OSM_AVATAR=<image>: their avatar)
        if sprites.layout.is_some() {
            scene.set_hud_info(
                &bm,
                false,
                0,
                std::fs::read(&a[2])
                    .ok()
                    .and_then(|b| osm_beatmap::pp::best(&b, 0, mods)),
                "osmium".into(),
                std::env::var_os("OSM_AVATAR")
                    .and_then(|p| osm_assets::decode_any(&std::fs::read(p).ok()?))
                    .map(std::sync::Arc::new),
                std::env::var_os("OSM_FLAG")
                    .and_then(|p| osm_assets::decode_any(&std::fs::read(p).ok()?))
                    .map(std::sync::Arc::new),
            );
            let i = scene.hud_info.clone();
            scene.set_hud_images(
                i.avatar.clone(),
                i.flag.clone(),
                std::env::var_os("OSM_TEAM")
                    .and_then(|p| osm_assets::decode_any(&std::fs::read(p).ok()?))
                    .map(std::sync::Arc::new),
            );
        }
        // its pp counter: the calculation runs on its own thread, fed by a first render
        if let Some(l) = sprites.layout.as_ref().filter(|l| {
            l.places("osu", osm_render::extras::hud_layout::Kind::Pp)
                .iter()
                .any(|p| *p != osm_render::extras::hud_layout::Place::Native)
        }) {
            let _ = l;
            // (OSM_PP=<score-pp@2x.png>: the suffix for a skin without one)
            if let Some(i) = std::env::var_os("OSM_PP")
                .and_then(|p| osm_assets::decode_png(&std::fs::read(p).ok()?))
            {
                osm_render::extras::hud_layout::set_pp_suffix(i)
            }
            scene.set_live_pp(
                std::fs::read(&a[2])
                    .ok()
                    .map(|b| osm_beatmap::pp::LiveFeed::spawn(b, 0, mods)),
            );
            scene.render_skinned(a[3].parse().expect("time_ms"), w, h, &sprites);
            std::thread::sleep(std::time::Duration::from_millis(1500));
        }
        let buf = scene.render_skinned(a[3].parse().expect("time_ms"), w, h, &sprites);
        std::fs::write(&a[4], to_ppm(&buf, w, h)).expect("write");
        return;
    }
    if a.first().map(String::as_str) == Some("--edit") {
        // osmium --edit <map.osu> <time_ms> <out.ppm> [w h]   (an editor frame; OSM_EDIT_KEYS="ctrl+A,ctrl+shift+D,D3,@100:200,...": keys pressed first, @x:y a click in the editor's own windows, #id a menu item, OSM_EDIT_CLICK=x,y: a click, OSM_EDIT_MOUSE=x,y: the mouse)
        use osm_assets::{Resources, SkinLookup};
        let res: Vec<Resources> = osm_assets::builtin();
        let builtin: Vec<&Resources> = res.iter().collect();
        let path = std::path::PathBuf::from(&a[1]);
        let skin = SkinLookup {
            beatmap_dir: path.parent().map(Into::into),
            skin_dir: std::env::var_os("OSM_SKIN").map(Into::into),
            builtin: &builtin,
            hires: true,
        };
        let sprites = osm_render::skinned::Sprites::load(&skin).expect("default sprites");
        let (w, h) = (
            a.get(4).and_then(|s| s.parse().ok()).unwrap_or(1280),
            a.get(5).and_then(|s| s.parse().ok()).unwrap_or(720),
        );
        let src = osm_beatmap::decode(&std::fs::read(&path).expect("read map"));
        let mut ed = osm_render::editor::Editor::new(
            path,
            src,
            300000.0,
            &skin,
            &builtin,
            &osm_render::options::Cfg::default(),
            None,
            "tip".into(),
            0.0,
            std::fs::read_to_string(osm_assets::local::dir().join("en.txt"))
                .unwrap_or_default()
                .lines()
                .filter_map(|l| l.split_once('='))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        );
        ed.set_time(a[2].parse().expect("time_ms"));
        let mouse = std::env::var("OSM_EDIT_MOUSE")
            .ok()
            .and_then(|m| {
                let (x, y) = m.split_once(',')?;
                Some((x.parse().ok()?, y.parse().ok()?))
            })
            .unwrap_or((0.0, 0.0));
        let binds: Vec<(&'static str, &'static str)> = osm_render::bindings::LIST
            .iter()
            .map(|l| (l.0, l.2))
            .collect();
        ed.set_env(osm_render::editor::Env {
            user: "Player".into(),
            skins: vec!["Default".into()],
            combo: sprites.combo.clone(),
            volumes: (80, 80),
        });
        let mut clock = 0.0;
        let mut form = |ed: &mut osm_render::editor::Editor, i: osm_render::form::In| {
            clock += 100.0;
            ed.update_forms(
                &osm_render::form::In {
                    now: clock,
                    frame: (w as f32, h as f32),
                    scale: 1.0,
                    ..i
                },
                &mut Default::default(),
            )
        };
        for k in std::env::var("OSM_EDIT_KEYS")
            .unwrap_or_default()
            .split(',')
            .filter(|k| !k.is_empty())
        {
            if let Some(m) = k.strip_prefix('@').and_then(|m| {
                let (x, y) = m.split_once(':')?;
                Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))
            }) {
                for down in [false, true, false] {
                    form(
                        &mut ed,
                        osm_render::form::In {
                            mouse: m,
                            down,
                            ..Default::default()
                        },
                    );
                }
                continue;
            }
            if let Some(id) = k.strip_prefix('#').and_then(|i| i.parse().ok()) {
                ed.menu_pick(id, &mut Default::default());
                continue;
            }
            let (ctrl, k) = match k.strip_prefix("ctrl+") {
                Some(k) => (true, k),
                None => (false, k),
            };
            let (shift, k) = match k.strip_prefix("shift+") {
                Some(k) => (true, k),
                None => (false, k),
            };
            let k: &'static str = Box::leak(k.to_string().into_boxed_str());
            if form(
                &mut ed,
                osm_render::form::In {
                    ctrl,
                    shift,
                    keys: vec![(k, true)],
                    ..Default::default()
                },
            )
            .1
            {
                continue;
            }
            ed.update(
                0.0,
                &osm_render::editor::In {
                    mouse,
                    ctrl,
                    shift,
                    keys: vec![(k, true)],
                    binds: binds.clone(),
                    ..Default::default()
                },
                (w, h),
            );
        }
        form(
            &mut ed,
            osm_render::form::In {
                mouse,
                ..Default::default()
            },
        );
        if let Some((x, y)) = std::env::var("OSM_EDIT_CLICK").ok().and_then(|m| {
            let (x, y) = m.split_once(',')?;
            Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))
        }) {
            ed.update(
                0.0,
                &osm_render::editor::In {
                    mouse: (x, y),
                    binds: binds.clone(),
                    ..Default::default()
                },
                (w, h),
            );
            ed.update(
                0.0,
                &osm_render::editor::In {
                    mouse: (x, y),
                    left: true,
                    left_down: true,
                    binds: binds.clone(),
                    ..Default::default()
                },
                (w, h),
            );
            ed.update(
                0.0,
                &osm_render::editor::In {
                    mouse: (x, y),
                    left_up: true,
                    binds: binds.clone(),
                    ..Default::default()
                },
                (w, h),
            );
        }
        // OSM_EDIT_MENU=x,y: the drawn menu bar, clicked at (x, y) then hovered at OSM_EDIT_MOUSE (window px)
        let menu = std::env::var("OSM_EDIT_MENU").ok().and_then(|m| {
            let (x, y) = m.split_once(',')?;
            Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))
        });
        let px = if menu.is_some() {
            osm_render::menubar::MenuBar::height(1.0)
        } else {
            0
        };
        let gh = h - px;
        ed.update(
            20000.0,
            &osm_render::editor::In {
                mouse: (mouse.0, mouse.1 - px as f32),
                binds,
                ..Default::default()
            },
            (w, gh),
        );
        let mut cv = ed.draw(20000.0, (w, gh), &sprites, mouse);
        if px == 0 {
            ed.draw_forms(&mut cv)
        }
        let mut inset = osm_render::menubar::Inset { px, chrome: None };
        if let Some(c) = menu {
            let items = ed.menu();
            let mut b = osm_render::menubar::MenuBar::new(&builtin);
            b.update(
                &items,
                0.0,
                &osm_render::menubar::In {
                    mouse: c,
                    press: true,
                    ..Default::default()
                },
                1.0,
            );
            b.update(
                &items,
                1000.0,
                &osm_render::menubar::In {
                    mouse,
                    ..Default::default()
                },
                1.0,
            );
            b.update(
                &items,
                2000.0,
                &osm_render::menubar::In {
                    mouse,
                    ..Default::default()
                },
                1.0,
            );
            let mut c = b.draw(&items, (w, h));
            ed.draw_forms(&mut c);
            inset.chrome = Some(c);
        }
        let cv = inset.compose(cv);
        std::fs::write(&a[3], to_ppm(&cv.raster(), w, h)).expect("write");
        return;
    }
    let a = &a[1..]; // --frame
    let (w, h) = (
        a.get(3).and_then(|s| s.parse().ok()).unwrap_or(640),
        a.get(4).and_then(|s| s.parse().ok()).unwrap_or(480),
    );
    let buf = Scene::new(&load(&a[0]), 0).render(a[1].parse().expect("time_ms"), w, h);
    std::fs::write(&a[2], to_ppm(&buf, w, h)).expect("write");
}
