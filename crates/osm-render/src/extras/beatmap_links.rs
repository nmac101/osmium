//! Beatmap links opening in osu!direct's beatmap dialog for everyone (cfg BeatmapLinksInDirect, on by default). Stable does it for
//! supporters only, with its own server's links in the chat.
use crate::options::Cfg;

/// Whether the option is on, with somewhere to look a beatmap up.
pub fn on(cfg: &Cfg) -> bool {
    super::enabled() && crate::direct::available() && cfg.bool("BeatmapLinksInDirect", true)
}

/// The beatmap (`'b'`) or mapset (`'s'`) a web link leads to, by id. `strict`: only what stable's chat takes, the links of `server`'s
/// "osu." website; else also those of its bare domain and of osu!'s own website, and `/beatmaps/<id>` without a ruleset.
pub fn parse(url: &str, server: &str, strict: bool) -> Option<(char, u32)> {
    let (host, path) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?
        .split_once('/')?;
    let own = host.strip_prefix("osu.") == Some(server);
    if !own && (strict || ![server, "osu.ppy.sh", "old.ppy.sh"].contains(&host)) {
        return None;
    }
    let id = |s: &str| {
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        s[..end].parse::<u32>().ok()
    };
    let path = path.replace("index.php", "");
    for (prefix, kind) in [
        ("b/", 'b'),
        ("s/", 's'),
        ("?p=beatmap&b=", 'b'),
        ("?p=beatmap&s=", 's'),
    ] {
        if let Some(r) = path.strip_prefix(prefix) {
            return Some((kind, id(r)?));
        }
    }
    if path.contains("/discussion/") {
        return None;
    }
    if let Some(r) = path.strip_prefix("beatmapsets/") {
        // "<set>#<mode>/<beatmap>": that difficulty
        let map = r
            .split_once('#')
            .and_then(|(_, f)| id(f.split_once('/')?.1));
        return map.map(|m| ('b', m)).or_else(|| Some(('s', id(r)?)));
    }
    path.strip_prefix("beatmaps/")
        .filter(|r| !strict || r.contains("?ruleset="))
        .and_then(|r| Some(('b', id(r)?)))
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn beatmap_links() {
        let p = |u: &str| parse(u, "example.com", false);
        for (u, want) in [
            ("https://osu.example.com/b/75", Some(('b', 75))),
            ("http://osu.example.com/s/1?x=2", Some(('s', 1))),
            ("https://osu.ppy.sh/beatmapsets/1#osu/75", Some(('b', 75))),
            ("https://osu.example.com/beatmapsets/3#/7", Some(('b', 7))),
            ("https://osu.ppy.sh/beatmapsets/1", Some(('s', 1))),
            ("https://osu.ppy.sh/beatmapsets/1#osu", Some(('s', 1))),
            ("https://example.com/beatmaps/75", Some(('b', 75))),
            (
                "https://osu.ppy.sh/index.php?p=beatmap&b=75&m=0",
                Some(('b', 75)),
            ),
            ("https://osu.ppy.sh/beatmapsets/1/discussion/75", None),
            ("https://osu.ppy.sh/beatmapsets?q=camellia", None),
            ("https://osu.ppy.sh/b/", None),
            ("https://osu.ppy.sh/b/99999999999", None),
            ("https://osu.ppy.sh/users/2", None),
            ("https://osu.ppy.sh.evil.com/b/75", None),
            ("https://youtube.com/b/75", None),
        ] {
            assert_eq!(p(u), want, "{u}")
        }
        // stable's own: its server's website only, and a ruleset in /beatmaps/ links
        let s = |u: &str| parse(u, "example.com", true);
        assert_eq!(s("https://osu.example.com/b/75"), Some(('b', 75)));
        assert_eq!(s("https://osu.ppy.sh/b/75"), None);
        assert_eq!(s("https://osu.example.com/beatmaps/75"), None);
        assert_eq!(
            s("https://osu.example.com/beatmaps/75?ruleset=osu"),
            Some(('b', 75))
        );
    }
}
