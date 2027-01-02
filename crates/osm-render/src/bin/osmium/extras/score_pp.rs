//! The "pp" after a lazer skin layout's pp counter, for skins without a `score-pp`: osu!(lazer)'s classic skin's, from ppy's osu-resources
//! (CC BY-NC 4.0), fetched once into `Data/lazer-ui` when a play first shows the counter; until it's in, the number stands alone.
use super::super::*;
use osm_audio::AtomicU64;

const SOURCE: &str = "https://raw.githubusercontent.com/ppy/osu-resources/657041ede6f5bf9c6c295ede602d70d02eb8fab5/osu.Game.Resources/Skins/Legacy/score-pp@2x.png";

/// Load the image in the background, fetching it first if it's missing (join the thread to wait for it).
pub(crate) fn load(inst: &Path) -> std::thread::JoinHandle<()> {
    let path = inst.join("Data").join("lazer-ui").join("score-pp@2x.png");
    std::thread::spawn(move || {
        if !path.is_file() {
            super::lazer_intro::fetch(SOURCE, &path, &AtomicU64::new(0));
        }
        match std::fs::read(&path)
            .ok()
            .and_then(|b| osm_assets::decode_png(&b))
        {
            Some(img) => osm_render::extras::hud_layout::set_pp_suffix(img),
            None => eprintln!("couldn't fetch score-pp@2x.png"),
        }
    })
}
