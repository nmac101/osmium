//! Where the import overlay's maps come from: the user's osu!(stable) install (its Songs/ folders) and osu!(lazer)'s library (its
//! database and content-addressed files). Both are only ever read; a picked set is copied into osmium's Songs/. Their skins are
//! imported from here too (`import_skins`).
use super::OnlineMap;
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

/// The installs maps are imported from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Stable,
    Lazer,
}

impl Source {
    pub const ALL: [Source; 2] = [Source::Stable, Source::Lazer];
    pub fn label(self) -> &'static str {
        match self {
            Source::Stable => "osu!(stable)",
            Source::Lazer => "osu!(lazer)",
        }
    }
    pub fn index(self) -> usize {
        self as usize
    }
}

/// One beatmap set of an install: the folder it has (stable) or gets (lazer) under Songs/, the row it shows as (`server_file` = the
/// folder), whether osmium has it already, its audio file and preview point (ms, −1: none).
#[derive(Clone, Debug, PartialEq)]
pub struct LocalSet {
    pub folder: String,
    pub map: OnlineMap,
    pub exists: bool,
    pub audio: String,
    pub preview: i32,
}

/// The Songs folder of the stable install `install` (its cfg's `BeatmapDirectory`).
pub fn stable_songs(install: &Path) -> PathBuf {
    crate::options::Cfg::load(install).songs_folder()
}

/// The sets in `install`'s Songs folder (osu!.db's entries, then folders it doesn't know read from their .osu files), by folder name.
/// `exists`: a folder of that name is in `songs` (osmium's Songs/) or the set id is in `have`.
pub fn scan_stable(
    install: &Path,
    songs: &Path,
    have: &std::collections::HashSet<u32>,
) -> Vec<LocalSet> {
    let src = stable_songs(install);
    let mut sets: std::collections::BTreeMap<String, LocalSet> = Default::default();
    #[allow(clippy::too_many_arguments)]
    let add = |sets: &mut std::collections::BTreeMap<String, LocalSet>,
               folder: &str,
               artist: &str,
               title: &str,
               creator: &str,
               status: u8,
               set_id: i32,
               diff: String,
               audio: &str,
               preview: i32| {
        let s = sets.entry(folder.to_lowercase()).or_insert_with(|| {
            let map = OnlineMap {
                server_file: folder.into(),
                artist: artist.into(),
                title: title.into(),
                creator: creator.into(),
                status,
                rating: 0.0,
                updated: String::new(),
                set_id: set_id.max(0) as u32,
                thread_id: 0,
                post_id: 0,
                beatmap_id: 0,
                has_video: false,
                has_storyboard: false,
                size: 0,
                size_no_video: 0,
                diffs: vec![],
            };
            LocalSet {
                folder: folder.into(),
                map,
                exists: false,
                audio: audio.into(),
                preview,
            }
        });
        s.map.diffs.push(diff);
    };
    let db = fs::read(install.join("osu!.db"))
        .ok()
        .and_then(|b| osm_db::parse_osu_db(&b).ok());
    let mut missing = std::collections::HashSet::new();
    for e in db.iter().flat_map(|d| &d.beatmaps) {
        if e.folder.is_empty() || missing.contains(&e.folder) {
            continue;
        }
        if !src.join(&e.folder).join(&e.osu_file).is_file() {
            if !src.join(&e.folder).is_dir() {
                missing.insert(e.folder.clone());
            }
            continue;
        }
        add(
            &mut sets,
            &e.folder,
            &e.artist,
            &e.title,
            &e.creator,
            e.ranked_status,
            e.set_id,
            format!("{}@{}", e.version, e.mode),
            &e.audio_file,
            e.preview_time,
        );
    }
    let known: std::collections::HashSet<String> = sets.keys().cloned().collect();
    let mut dirs: Vec<PathBuf> = fs::read_dir(&src)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    for d in dirs {
        let folder = d
            .file_name()
            .map_or(String::new(), |f| f.to_string_lossy().into_owned());
        if known.contains(&folder.to_lowercase()) || folder == "Failed" {
            continue;
        }
        let mut files: Vec<PathBuf> = fs::read_dir(&d)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("osu")))
            .collect();
        files.sort();
        for f in files {
            let Ok(bytes) = fs::read(&f) else { continue };
            let bm = osm_beatmap::parse(&osm_beatmap::decode(&bytes));
            let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.trim()).to_string();
            let mode = bm
                .general
                .get("Mode")
                .and_then(|v| v.trim().parse::<u8>().ok())
                .unwrap_or(0);
            let g = |k: &str| bm.general.get(k).map_or("", |s| s.trim()).to_string();
            add(
                &mut sets,
                &folder,
                &m("Artist"),
                &m("Title"),
                &m("Creator"),
                0,
                m("BeatmapSetID").parse().unwrap_or(-1),
                format!("{}@{mode}", m("Version")),
                &g("AudioFilename"),
                g("PreviewTime").parse().unwrap_or(-1),
            );
        }
    }
    let mut v: Vec<LocalSet> = sets.into_values().collect();
    for s in &mut v {
        by_ruleset(&mut s.map.diffs)
    }
    for s in &mut v {
        s.exists =
            songs.join(&s.folder).exists() || (s.map.set_id > 0 && have.contains(&s.map.set_id))
    }
    v
}

/// Copies the set folder `src` into `inst`'s Songs/ under its own name (`install_folder`); `progress` gets the share of its bytes copied
/// (0..1) after each file.
pub fn copy_stable_set(
    src: &Path,
    inst: &Path,
    progress: &mut dyn FnMut(f64),
) -> io::Result<PathBuf> {
    let name = src
        .file_name()
        .ok_or(io::ErrorKind::InvalidInput)?
        .to_string_lossy()
        .into_owned();
    let (total, mut done) = (dir_size(src).max(1), 0u64);
    let dest = osm_assets::songs_dir(inst).join(&name);
    install_folder(inst, &dest, |stage| {
        copy_dir(src, stage, &mut |n| {
            done += n;
            progress(done as f64 / total as f64)
        })
    })
}

fn dir_size(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| {
            let p = e.path();
            if p.is_dir() {
                dir_size(&p)
            } else {
                e.metadata().map_or(0, |m| m.len())
            }
        })
        .sum()
}

/// Makes the folder `dest` (in `inst`'s Songs/ or Skins/) with `fill`: built in Downloads/ first, then moved in whole, so the Songs
/// watcher sees one finished folder. Refuses a folder that is already there.
fn install_folder(
    inst: &Path,
    dest: &Path,
    fill: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    if dest.exists() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let name = dest.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let stage = inst
        .join("Downloads")
        .join(format!("{}.importing", name.to_string_lossy()));
    let _ = fs::remove_dir_all(&stage);
    let r = fs::create_dir_all(&stage)
        .and_then(|_| fill(&stage))
        .and_then(|_| {
            fs::rename(&stage, dest).or_else(|_| {
                copy_dir(&stage, dest, &mut |_| ()).inspect_err(|_| {
                    let _ = fs::remove_dir_all(dest);
                })
            })
        });
    let _ = fs::remove_dir_all(&stage);
    osm_assets::forget_listings();
    r.map(|_| dest.to_path_buf())
}

/// Copies every skin of `data` (stable's install folder / lazer's data folder) that `inst`'s Skins/ has no folder of that name for.
/// Returns the skins imported and how many couldn't be.
// shortcut: a skin counts as imported by its name alone, so one updated in stable / lazer isn't copied again until its folder is deleted
pub fn import_skins(
    source: Source,
    data: &Path,
    inst: &Path,
) -> Result<(Vec<String>, usize), String> {
    let skins: Vec<(String, LazerFiles)> = match source {
        Source::Stable => fs::read_dir(data.join("Skins"))
            .map_err(|e| e.to_string())?
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| Some((e.file_name().into_string().ok()?, vec![])))
            .collect(),
        Source::Lazer => {
            let bytes = fs::read(data.join("client.realm")).map_err(|e| e.to_string())?;
            let mut taken = Default::default();
            osm_db::lazer::read_skins(bytes)?
                .into_iter()
                .map(|(name, files)| (folder_name(&name, &mut taken), files))
                .collect()
        }
    };
    let (mut ok, mut failed) = (vec![], 0);
    for (name, files) in skins {
        let dest = inst.join("Skins").join(&name);
        if dest.exists() {
            continue;
        }
        let r = install_folder(inst, &dest, |stage| match source {
            Source::Stable => copy_dir(&data.join("Skins").join(&name), stage, &mut |_| ()),
            Source::Lazer => copy_lazer_files(data, &files, stage, &mut |_| ()),
        });
        match r {
            Ok(_) => ok.push(name),
            Err(e) => {
                eprintln!("importing the skin {name:?} from {}: {e}", source.label());
                failed += 1
            }
        }
    }
    Ok((ok, failed))
}

/// `name` as a folder name: Windows' invalid characters dropped, " (2)" etc. after one already in `taken` (lower case).
fn folder_name(name: &str, taken: &mut std::collections::HashSet<String>) -> String {
    let base: String = name
        .chars()
        .filter(|&c| c >= ' ' && !"\"<>|:*?\\/".contains(c))
        .collect();
    let base = match base.trim_end_matches(['.', ' ']) {
        "" => "Unknown",
        b => b,
    };
    let mut folder = base.to_string();
    for n in 2.. {
        if taken.insert(folder.to_lowercase()) {
            break;
        }
        folder = format!("{base} ({n})")
    }
    folder
}

/// `copied` gets each file's size once it is copied.
fn copy_dir(src: &Path, dst: &Path, copied: &mut dyn FnMut(u64)) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)? {
        let e = e?;
        let (p, to) = (e.path(), dst.join(e.file_name()));
        if p.is_dir() {
            copy_dir(&p, &to, copied)?
        } else {
            copied(fs::copy(&p, &to)?)
        }
    }
    Ok(())
}

/// Difficulties ("name@mode") grouped by ruleset, osu! / taiko / catch / mania, as osu!direct lists them (the row's mode icons run
/// in this order); each ruleset's keep their order.
fn by_ruleset(diffs: &mut [String]) {
    diffs.sort_by_key(|d| {
        d.rsplit_once('@')
            .and_then(|(_, m)| m.parse::<u8>().ok())
            .unwrap_or(0)
    })
}

/// A set's file list in lazer: (name in the set, content hash).
pub type LazerFiles = Vec<(String, String)>;

/// The sets of lazer's library at `data_dir` (its `client.realm`, read into memory; nothing there is written) with each set's file list,
/// keyed by the folder name it gets: "<online id> <artist> - <title>" (no id: without it) like an osu!direct download's, Windows'
/// invalid characters dropped, " (2)" etc. after a repeated name. `exists` as for stable.
pub fn scan_lazer(
    data_dir: &Path,
    songs: &Path,
    have: &std::collections::HashSet<u32>,
) -> Result<(Vec<LocalSet>, HashMap<String, LazerFiles>), String> {
    let bytes = fs::read(data_dir.join("client.realm"))
        .map_err(|e| format!("reading osu!(lazer)'s database: {e}"))?;
    let mut sets = osm_db::lazer::read_sets(bytes)?;
    sets.sort_by_cached_key(|s| (s.artist.to_lowercase(), s.title.to_lowercase()));
    let (mut out, mut files, mut taken) =
        (vec![], HashMap::new(), std::collections::HashSet::new());
    for s in sets {
        let name = if s.online_id > 0 {
            format!("{} {} - {}", s.online_id, s.artist, s.title)
        } else {
            format!("{} - {}", s.artist, s.title)
        };
        let folder = folder_name(&name, &mut taken);
        let status = match s.status {
            1 => 4,
            2 => 5,
            3 => 6,
            4 => 7,
            _ => 2,
        };
        let set_id = u32::try_from(s.online_id).unwrap_or(0);
        let map = OnlineMap {
            server_file: folder.clone(),
            artist: s.artist,
            title: s.title,
            creator: s.creator,
            status,
            rating: 0.0,
            updated: String::new(),
            set_id,
            thread_id: 0,
            post_id: 0,
            beatmap_id: 0,
            has_video: false,
            has_storyboard: false,
            size: 0,
            size_no_video: 0,
            diffs: s
                .diffs
                .iter()
                .map(|(n, m)| format!("{n}@{}", (*m).max(0)))
                .collect(),
        };
        let mut map = map;
        by_ruleset(&mut map.diffs);
        // a pack's first difficulty may name audio the set doesn't have: its first audio file then
        let audio = if s.files.iter().any(|f| f.0.eq_ignore_ascii_case(&s.audio)) {
            s.audio
        } else {
            s.files
                .iter()
                .map(|f| &f.0)
                .find(|n| {
                    [".mp3", ".ogg", ".wav"]
                        .iter()
                        .any(|x| n.to_lowercase().ends_with(x))
                })
                .cloned()
                .unwrap_or_default()
        };
        let exists = songs.join(&folder).exists() || (set_id > 0 && have.contains(&set_id));
        out.push(LocalSet {
            folder: folder.clone(),
            map,
            exists,
            audio,
            preview: s.preview.clamp(-1, i32::MAX as i64) as i32,
        });
        files.insert(folder, s.files);
    }
    Ok((out, files))
}

/// A lazer set's file by its name in the set (case-insensitive), in lazer's file store.
pub fn lazer_file(data_dir: &Path, files: &LazerFiles, name: &str) -> Option<PathBuf> {
    files
        .iter()
        .find(|f| f.0.eq_ignore_ascii_case(name))
        .and_then(|f| osm_db::lazer::file_path(data_dir, &f.1))
}

/// Rebuilds a lazer set as Songs/<folder> in `inst` (`install_folder`): every file copied from lazer's store under its name in the
/// set; a name that would leave the folder (absolute, "..", a drive) or a missing file fails the set. `progress`: as `copy_stable_set`'s.
pub fn copy_lazer_set(
    data_dir: &Path,
    files: &LazerFiles,
    folder: &str,
    inst: &Path,
    progress: &mut dyn FnMut(f64),
) -> io::Result<PathBuf> {
    let total: u64 = files
        .iter()
        .filter_map(|f| osm_db::lazer::file_path(data_dir, &f.1))
        .map(|p| fs::metadata(p).map_or(0, |m| m.len()))
        .sum::<u64>()
        .max(1);
    let mut done = 0u64;
    let dest = osm_assets::songs_dir(inst).join(folder);
    install_folder(inst, &dest, |stage| {
        copy_lazer_files(data_dir, files, stage, &mut |n| {
            done += n;
            progress(done as f64 / total as f64)
        })
    })
}

/// A lazer set's or skin's files copied into `dir` under their names; `copied` gets each one's size once it is copied.
fn copy_lazer_files(
    data_dir: &Path,
    files: &LazerFiles,
    dir: &Path,
    copied: &mut dyn FnMut(u64),
) -> io::Result<()> {
    for (name, hash) in files {
        let (from, to) = lazer_paths(data_dir, dir, name, hash)?;
        copied(fs::copy(&from, &to)?)
    }
    Ok(())
}

/// A lazer set's file `name` (content `hash`): where lazer keeps it and where it goes under `dir` (its folders made). A name that
/// would leave `dir` (absolute, "..", a drive) is an error.
fn lazer_paths(
    data_dir: &Path,
    dir: &Path,
    name: &str,
    hash: &str,
) -> io::Result<(PathBuf, PathBuf)> {
    let parts: Vec<&str> = name
        .split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    if parts.is_empty() || parts.iter().any(|p| *p == ".." || p.contains(':')) {
        return Err(io::Error::other(format!("unsafe file name {name:?}")));
    }
    let to = parts.iter().fold(dir.to_path_buf(), |p, s| p.join(s));
    if let Some(d) = to.parent() {
        fs::create_dir_all(d)?
    }
    let from = osm_db::lazer::file_path(data_dir, hash)
        .ok_or_else(|| io::Error::other(format!("bad hash for {name:?}")))?;
    Ok((from, to))
}

/// A link at `to` to lazer's file `from`, never a copy (lazer's file is never opened for writing; the game replaces files it saves
/// by renaming a new one over them, which replaces the link): a symbolic link, or on Windows a hard link (a symbolic one needs
/// developer mode there).
// shortcut: on Windows a library on another drive than the data folder can't be hard-linked and, without developer mode, its sets are skipped; copy them if that matters
fn link(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(from, to);
    #[cfg(windows)]
    return fs::hard_link(from, to).or_else(|_| std::os::windows::fs::symlink_file(from, to));
    #[cfg(not(any(unix, windows)))]
    return Err(io::ErrorKind::Unsupported.into());
}

/// Keeps `dir` a Songs folder of lazer's library at `data_dir`: each set a folder (`scan_lazer`'s names) of links to lazer's files.
/// Sets it has already stay as they are; a folder of a set lazer no longer has goes when it holds nothing but symbolic links (a hard
/// link still has the file, and anything else is the user's). Returns the sets added and the ones that couldn't be.
// shortcut: built at start-up only; sets imported into lazer while the game runs show after a restart
pub fn mirror_lazer(data_dir: &Path, dir: &Path) -> Result<(usize, usize), String> {
    let (sets, files) = scan_lazer(data_dir, dir, &Default::default())?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let keep: std::collections::HashSet<String> =
        sets.iter().map(|s| s.folder.to_lowercase()).collect();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if !keep.contains(&e.file_name().to_string_lossy().to_lowercase())
            && p.is_dir()
            && only_symlinks(&p)
        {
            let _ = fs::remove_dir_all(&p);
        }
    }
    let (mut added, mut failed) = (0, 0);
    for s in sets.iter().filter(|s| !s.exists) {
        let (dest, stage) = (
            dir.join(&s.folder),
            dir.join(format!("{}.linking", s.folder)),
        );
        let _ = fs::remove_dir_all(&stage);
        let r = fs::create_dir_all(&stage)
            .and_then(|_| {
                files[&s.folder].iter().try_for_each(|(name, hash)| {
                    let (from, to) = lazer_paths(data_dir, &stage, name, hash)?;
                    link(&from, &to)
                })
            })
            .and_then(|_| fs::rename(&stage, &dest));
        if r.is_ok() {
            added += 1
        } else {
            let _ = fs::remove_dir_all(&stage);
            failed += 1
        }
    }
    osm_assets::forget_listings();
    Ok((added, failed))
}

/// `dir` holds files, and every one of them (in sub-folders too) is a symbolic link.
fn only_symlinks(dir: &Path) -> bool {
    fn walk(d: &Path, any: &mut bool) -> bool {
        fs::read_dir(d)
            .into_iter()
            .flatten()
            .flatten()
            .all(|e| match e.file_type() {
                Ok(t) if t.is_symlink() => {
                    *any = true;
                    true
                }
                Ok(t) if t.is_dir() => walk(&e.path(), any),
                _ => false,
            })
    }
    let mut any = false;
    walk(dir, &mut any) && any
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_and_copies_a_stable_install() {
        let root = std::env::temp_dir().join(format!("osm-stable-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (stable, inst) = (root.join("stable"), root.join("osmium"));
        let osu = |artist: &str, ver: &str, mode: u8, set: i32| {
            format!("osu file format v14\n[General]\nMode: {mode}\n[Metadata]\nTitle:T\nArtist:{artist}\nCreator:C\nVersion:{ver}\nBeatmapSetID:{set}\n")
        };
        fs::create_dir_all(stable.join("Songs/1 A - T/sb")).unwrap();
        fs::write(stable.join("Songs/1 A - T/a.osu"), osu("A", "Easy", 0, 1)).unwrap();
        fs::write(stable.join("Songs/1 A - T/b.osu"), osu("A", "Hard", 3, 1)).unwrap();
        fs::write(stable.join("Songs/1 A - T/c.osu"), osu("A", "Taiko", 1, 1)).unwrap();
        fs::write(stable.join("Songs/1 A - T/sb/x.png"), b"png").unwrap();
        fs::create_dir_all(stable.join("Songs/2 B - T")).unwrap();
        fs::write(stable.join("Songs/2 B - T/a.osu"), osu("B", "Normal", 1, 2)).unwrap();
        fs::create_dir_all(stable.join("Songs/empty")).unwrap();
        for d in ["Songs/2 B - T", "Downloads"] {
            fs::create_dir_all(inst.join(d)).unwrap()
        }
        let sets = scan_stable(&stable, &inst.join("Songs"), &Default::default());
        assert_eq!(
            sets.iter()
                .map(|s| (s.folder.as_str(), s.exists, s.map.diffs.len()))
                .collect::<Vec<_>>(),
            [("1 A - T", false, 3), ("2 B - T", true, 1)]
        );
        assert_eq!((sets[0].map.artist.as_str(), sets[0].map.set_id), ("A", 1));
        // files a (osu!), b (mania), c (taiko): grouped by ruleset
        assert_eq!(sets[0].map.diffs, ["Easy@0", "Taiko@1", "Hard@3"]);
        assert_eq!(
            (
                sets[0].map.server_file.as_str(),
                sets[0].audio.as_str(),
                sets[0].preview
            ),
            ("1 A - T", "", -1)
        );
        // set ids osmium has count as imported too
        assert!(scan_stable(&stable, &inst.join("Songs"), &[1].into())[0].exists);
        let mut seen = vec![];
        let dest =
            copy_stable_set(&stable.join("Songs/1 A - T"), &inst, &mut |p| seen.push(p)).unwrap();
        // the share of the set's bytes, after each of its 4 files, up to all of it
        assert!(seen.len() == 4 && seen.windows(2).all(|w| w[0] < w[1]) && seen[3] == 1.0);
        assert!(
            dest.join("sb/x.png").is_file()
                && dest.join("b.osu").is_file()
                && stable.join("Songs/1 A - T/a.osu").is_file()
        );
        assert_eq!(fs::read_dir(inst.join("Downloads")).unwrap().count(), 0);
        assert!(copy_stable_set(&stable.join("Songs/2 B - T"), &inst, &mut |_| ()).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn imports_skins() {
        let root = std::env::temp_dir().join(format!("osm-skin-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (stable, lazer, inst) = (root.join("stable"), root.join("lazer"), root.join("osmium"));
        for d in ["Skins/Mine", "Skins/New/sub"] {
            fs::create_dir_all(stable.join(d)).unwrap()
        }
        fs::write(stable.join("Skins/Mine/skin.ini"), "stable's").unwrap();
        fs::write(stable.join("Skins/New/sub/a.png"), "a").unwrap();
        fs::write(stable.join("Skins/loose.txt"), "x").unwrap();
        fs::create_dir_all(inst.join("Skins/Mine")).unwrap();
        fs::write(inst.join("Skins/Mine/skin.ini"), "osmium's").unwrap();
        // a skin that is there already stays as it is
        assert_eq!(
            import_skins(Source::Stable, &stable, &inst).unwrap(),
            (vec!["New".to_string()], 0)
        );
        assert!(inst.join("Skins/New/sub/a.png").is_file());
        assert_eq!(
            fs::read_to_string(inst.join("Skins/Mine/skin.ini")).unwrap(),
            "osmium's"
        );
        assert_eq!(
            import_skins(Source::Stable, &stable, &inst).unwrap(),
            (vec![], 0)
        );
        // lazer: "Skin 0" gets its files back under their names, "Skin 1"'s are missing from the store
        fs::create_dir_all(&lazer).unwrap();
        let realm = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../osm-db/tests/fixtures/lazer-like.realm"
        );
        fs::copy(realm, lazer.join("client.realm")).unwrap();
        let skins = osm_db::lazer::read_skins(fs::read(realm).unwrap()).unwrap();
        for (n, h) in &skins.iter().find(|s| s.0 == "Skin 0").unwrap().1 {
            let p = osm_db::lazer::file_path(&lazer, h).unwrap();
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, n).unwrap()
        }
        assert_eq!(
            import_skins(Source::Lazer, &lazer, &inst).unwrap(),
            (vec!["Skin 0".to_string()], 1)
        );
        assert_eq!(
            fs::read_to_string(inst.join("Skins/Skin 0/fonts/score-0.png")).unwrap(),
            "fonts/score-0.png"
        );
        assert!(!inst.join("Skins/Skin 1").exists());
        let mut taken = Default::default();
        assert_eq!(folder_name("a: b?.", &mut taken), "a b");
        assert_eq!(folder_name("A b", &mut taken), "A b (2)");
        assert_eq!(folder_name("...", &mut taken), "Unknown");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn scans_and_rebuilds_lazer_sets() {
        let root = std::env::temp_dir().join(format!("osm-lazer-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (lazer, inst) = (root.join("lazer"), root.join("osmium"));
        fs::create_dir_all(&lazer).unwrap();
        for d in ["Songs/1299 Artist 299 - Title 299", "Downloads"] {
            fs::create_dir_all(inst.join(d)).unwrap()
        }
        // the lazer-shaped fixture database (synthetic sets, see osm-db's tests)
        fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../osm-db/tests/fixtures/lazer-like.realm"
            ),
            lazer.join("client.realm"),
        )
        .unwrap();
        let (sets, files) = scan_lazer(&lazer, &inst.join("Songs"), &[1298].into()).unwrap();
        assert_eq!(sets.len(), 298);
        let s = sets
            .iter()
            .find(|s| s.folder == "1100 Artist 100 - Title 100")
            .unwrap();
        assert_eq!(
            (
                s.map.status,
                s.map.diffs.as_slice(),
                s.audio.as_str(),
                s.preview,
                s.exists
            ),
            (
                2,
                &["Diff 0@0".to_string(), "Diff 1@1".to_string()][..],
                "audio.mp3",
                1000,
                false
            )
        );
        // difficulties grouped by ruleset (set 299's are mania then osu! in the database)
        assert_eq!(
            sets.iter()
                .find(|s| s.map.set_id == 1299)
                .unwrap()
                .map
                .diffs,
            ["Diff 1@0", "Diff 0@3"]
        );
        // already in osmium: by folder name, or by set id
        assert!(
            sets.iter().find(|s| s.map.set_id == 1299).unwrap().exists
                && sets.iter().find(|s| s.map.set_id == 1298).unwrap().exists
        );
        // the set without an online id has no number in its name
        assert!(sets
            .iter()
            .any(|s| s.folder == "Artist 7 - Title 7" && s.map.set_id == 0));
        // lazer's store holds the files by hash; the copy gets them back under their names
        let f = &files["1100 Artist 100 - Title 100"];
        for (n, h) in f {
            let p = osm_db::lazer::file_path(&lazer, h).unwrap();
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, n).unwrap()
        }
        let mut last = 0.0;
        let dest = copy_lazer_set(&lazer, f, "1100 Artist 100 - Title 100", &inst, &mut |p| {
            last = p
        })
        .unwrap();
        assert_eq!(last, 1.0);
        assert_eq!(
            fs::read_to_string(dest.join("sb/bg.jpg")).unwrap(),
            "sb/bg.jpg"
        );
        assert_eq!(
            fs::read_to_string(dest.join("map 100.osu")).unwrap(),
            "map 100.osu"
        );
        assert_eq!(
            lazer_file(&lazer, f, "AUDIO.MP3"),
            osm_db::lazer::file_path(&lazer, &f[0].1)
        );
        // a missing file or a name leaving the folder fails the set and leaves nothing behind
        assert!(copy_lazer_set(
            &lazer,
            &files["1101 Artist 101 - Title 101"],
            "1101 Artist 101 - Title 101",
            &inst,
            &mut |_| ()
        )
        .is_err());
        assert!(copy_lazer_set(
            &lazer,
            &vec![("../evil".into(), f[0].1.clone())],
            "x",
            &inst,
            &mut |_| ()
        )
        .is_err());
        assert!(
            !inst.join("Songs/1101 Artist 101 - Title 101").exists()
                && !inst.join("Songs/x").exists()
                && !root.join("osmium/evil").exists()
        );
        assert_eq!(fs::read_dir(inst.join("Downloads")).unwrap().count(), 0);
        // lazer's library as a Songs folder: each set a folder of links to lazer's files; a stale folder of only links goes, the user's stays
        #[cfg(unix)]
        {
            let mirror = root.join("mirror");
            fs::create_dir_all(mirror.join("gone")).unwrap();
            std::os::unix::fs::symlink(lazer.join("client.realm"), mirror.join("gone/a.osu"))
                .unwrap();
            fs::create_dir_all(mirror.join("mine")).unwrap();
            fs::write(mirror.join("mine/a.osu"), "x").unwrap();
            // (set 11's 5000-letter title makes a name too long for a folder: skipped, nothing of it left behind)
            assert_eq!(mirror_lazer(&lazer, &mirror).unwrap(), (297, 1));
            assert_eq!(fs::read_dir(&mirror).unwrap().count(), 298);
            let set = mirror.join("1100 Artist 100 - Title 100");
            assert!(fs::symlink_metadata(set.join("sb/bg.jpg"))
                .unwrap()
                .file_type()
                .is_symlink());
            assert_eq!(
                fs::read_to_string(set.join("map 100.osu")).unwrap(),
                "map 100.osu"
            );
            assert!(!mirror.join("gone").exists() && mirror.join("mine/a.osu").is_file());
            // the next start adds nothing; lazer's files are untouched
            assert_eq!(mirror_lazer(&lazer, &mirror).unwrap(), (0, 1));
            assert_eq!(
                fs::read_to_string(osm_db::lazer::file_path(&lazer, &f[0].1).unwrap()).unwrap(),
                f[0].0
            );
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
