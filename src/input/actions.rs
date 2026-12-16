//! The action picker and typed commands share the same names and bindings.
use super::*;

pub(crate) struct Action {
    pub name: &'static str,
    pub label: &'static str,
    pub key: &'static str,
}

const fn action(name: &'static str, label: &'static str, key: &'static str) -> Action {
    Action { name, label, key }
}

pub(super) const ACTIONS: &[Action] = &[
    action("find", "Search all tracks", "F"),
    action("add", "Add music", "a"),
    action("mixnext", "Mix upcoming songs after this track", "O"),
    action("random", "Start a random mix", "o"),
    action("now", "Now playing", "f"),
    action("queue", "Play queue", "8"),
    action("lyrics", "Show lyrics", "9"),
    action("captions", "Lyrics in Now Playing", "f c"),
    action("youtube", "Find music on YouTube", "y"),
    action("downloads", "Downloads", "D"),
    action("theme", "Choose a theme", "t"),
    action("help", "Keyboard shortcuts", "?"),
    action("home", "Home", "H"),
    action("library", "Library tracks", "1"),
    action("albums", "Albums", "2"),
    action("artists", "Artists", "3"),
    action("genres", "Genres", "4"),
    action("folders", "Folders", "5"),
    action("playlists", "Playlists", "6"),
    action("liked", "Liked tracks", "7"),
    action("search", "Search this view", "/"),
    action("like", "Toggle liked", "L"),
    action("playlist", "Add to playlist", "Ctrl+P"),
    action("enqueue", "Add to queue", "e"),
    action("info", "Track details", "i"),
    action("play", "Resume playback", "Space"),
    action("pause", "Pause playback", "Space"),
    action("previous", "Previous track", "p"),
    action("next", "Next track", "n"),
    action("shuffle", "Toggle shuffle", "s"),
    action("repeat", "Cycle repeat mode", "r"),
    action("mute", "Toggle mute", "m"),
    action("stop", "Stop playback", "X"),
    action("grid", "Switch grid / list", "V"),
    action("thumbnails", "Toggle thumbnails", "T"),
    action("cover", "Toggle cover art", "z"),
    action("visualizer", "Toggle visualizer", "v"),
    action("sphere", "Sphere visualizer", ""),
    action("wave", "Wave visualizer", ""),
    action("cube", "Cube visualizer", ""),
    action("spectrum", "Spectrum visualizer", ""),
    action("discord", "Discord sharing status", ""),
    action("rescan", "Rescan music folders", "R"),
];

// Only show potentially destructive commands after the user types them in
// full. For example, selecting the first match for :q must never open Queue.
pub(crate) fn explicit_command(query: &str) -> Option<&'static str> {
    let q = query.trim().trim_start_matches(':').to_ascii_lowercase();
    match q.as_str() {
        "q" | "quit" => Some("Enter to quit and save"),
        "clearsearches" => Some("Enter to clear recent searches"),
        "prev" | "back" | "fullscreen" | "kurotheme" | "colorscheme" => {
            Some("Enter to run command")
        }
        _ => match q.split_once(' ')? {
            (
                "volume" | "vol" | "lyrics" | "search" | "theme" | "kurotheme" | "colorscheme"
                | "discord",
                _,
            ) => Some("Enter to run command"),
            _ => None,
        },
    }
}

impl App {
    pub(crate) fn actions(&self, query: &str) -> Vec<&'static Action> {
        if explicit_command(query).is_some() {
            return vec![];
        }
        let q = query.trim().trim_start_matches(':').to_lowercase();
        let mut results: Vec<_> = ACTIONS
            .iter()
            .filter(|action| {
                match action.name {
                    _ if action.name == q && matches!(action.name, "play" | "pause") => {
                        return true;
                    }
                    "search" if self.view.tab == View::Downloads && !self.transfers.installed => {
                        return false;
                    }
                    "play" if self.player.active && !self.player.paused => return false,
                    "pause" if !self.player.active || self.player.paused => return false,
                    "grid"
                        if matches!(
                            self.view.tab,
                            View::Queue | View::YouTube | View::Downloads | View::Lyrics
                        ) =>
                    {
                        return false;
                    }
                    "thumbnails" if self.view.tab == View::Lyrics => return false,
                    "enqueue" if self.fullscreen || self.view.tab == View::Lyrics => {
                        return false;
                    }
                    _ => {}
                }
                action.name.contains(&q) || action.label.to_lowercase().contains(&q)
            })
            .collect();
        results.sort_by_key(|action| (action.name != q, !action.name.starts_with(&q)));
        results
    }

    pub(super) fn action_key(
        &mut self,
        key: KeyEvent,
        text: &mut String,
        index: &mut usize,
    ) -> bool {
        let matches = self.actions(text);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let last = matches.len().saturating_sub(1);
        match (key.code, ctrl) {
            (Up, _) | (Char('p'), true) => *index = index.saturating_sub(1),
            (Down, _) | (Char('n'), true) => *index = (*index + 1).min(last),
            (PageDown, _) => *index = (*index + 6).min(last),
            (PageUp, _) => *index = index.saturating_sub(6),
            (KeyCode::Tab, _) => {
                if let Some(action) = matches.get(*index) {
                    *text = action.name.into();
                    *index = 0;
                }
            }
            (Enter, _) => {
                if let Some(action) = matches.get(*index) {
                    *text = action.name.into();
                }
                return false;
            }
            _ => {
                *index = 0;
                return false;
            }
        }
        true
    }
}
