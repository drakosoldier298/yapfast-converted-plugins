//! Better Folders: an open folder's servers in a column of their own beside
//! the server rail, and the folder tweaks.
//!
//! A port of Vencord's BetterFolders (GPL-3.0-or-later; juby, AutumnVN,
//! Nuckyz; also in Equicord) and BetterDiscord's ServerFolders (DevilBro),
//! built from their source. Yapfast draws the column (`ui.set_column`): a
//! folder listed there stays closed in the rail and its servers show in the
//! column with the rail's own tiles, as `FolderSideBar.tsx` renders a second
//! guilds bar for the expanded folders. The tweaks follow `index.tsx`'s flux
//! handlers: CHANNEL_SELECT (close all, force open, close the server's
//! folder), TOGGLE_GUILD_FOLDER_EXPAND (close others), and the home button.
//!
//! Local tweak: a folder's right-click menu moves it up or down in the
//! column and the order is kept in storage. Yapfast's column entries do
//! not drag (and there is no reorder input for them), so the menu rows
//! are the reorder gesture; upstream request: yapfast/yapfast#685.

use std::collections::BTreeSet;

use kit::Host;
use kit::rail::{PlaceMark, Spot};
use yapfast_pdk::call::HostReturn;
use yapfast_pdk::discord::RailEntry;
use yapfast_pdk::json::{Value, json};
use yapfast_pdk::prelude::*;
use yapfast_pdk::ui::{Column, ColumnEntry};

const MANIFEST: &str = include_str!("../yapfast-plugin.json");

/// The custom folder order in the column: folder ids, as moved.
const KEY_ORDER: &str = "folder_order";

/// One folder of the rail, as `servers.folders` lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderInfo {
    pub id: String,
    pub name: Option<String>,
    pub servers: Vec<String>,
}

#[derive(Default)]
struct BetterFolders {
    host: Host,
    /// The rail's folders in order, and which are open.
    folders: Vec<FolderInfo>,
    open: BTreeSet<String>,
    /// The folders whose tile carries this plugin's count badge.
    badged: BTreeSet<String>,
    /// The server the open conversation is in, or none at home.
    last_server: Option<String>,
    /// Folders this plugin is closing itself (close others), whose toggles
    /// close nothing more.
    closing: BTreeSet<String>,
    /// The custom folder order in the column, as moved by the folder
    /// menu; folders it does not name follow in the rail's order.
    order: Vec<String>,
}

/// The folders and their open state, read from a `servers.folders` answer or a
/// `folders_change` payload.
pub fn read_folders(entries: &[RailEntry]) -> (Vec<FolderInfo>, BTreeSet<String>) {
    let mut folders = Vec::new();
    let mut open = BTreeSet::new();
    for entry in entries {
        let Some(folder) = &entry.folder else {
            continue;
        };
        let Some(id) = folder.id.clone() else {
            continue;
        };
        if folder.open == Some(true) {
            open.insert(id.clone());
        }
        folders.push(FolderInfo {
            id,
            name: folder.name.clone(),
            servers: entry.servers.clone(),
        });
    }
    (folders, open)
}

/// Folder ids only (`discord-folder:<n>`), first occurrence wins.
fn clean_folders(raw: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in raw {
        let id = id.trim().to_owned();
        if id.strip_prefix("discord-folder:").is_some_and(|n| !n.is_empty()) && !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Move `id` one step toward the front (`up = true`) or the back.
/// False when absent or already at that end.
fn move_in(list: &mut Vec<String>, id: &str, up: bool) -> bool {
    let Some(pos) = list.iter().position(|held| held == id) else {
        return false;
    };
    if up {
        if pos == 0 {
            return false;
        }
        list.swap(pos, pos - 1);
    } else {
        if pos + 1 >= list.len() {
            return false;
        }
        list.swap(pos, pos + 1);
    }
    true
}

impl BetterFolders {
    fn on(&self, key: &str) -> bool {
        io::boolean(&self.host, key)
    }

    fn folder_of(&self, server: &str) -> Option<&FolderInfo> {
        self.folders
            .iter()
            .find(|folder| folder.servers.iter().any(|held| held == server))
    }

    fn ask_folders(&mut self) {
        if let Some(answer) = kit::folders::folders().ask(&mut self.host, "folders") {
            self.take_folders(&answer);
        }
    }

    fn take_folders(&mut self, answer: &HostReturn) {
        if let Some(entries) = kit::folders::read(answer) {
            let (folders, open) = read_folders(&entries);
            self.folders = folders;
            self.open = open;
            self.draw();
            self.badge();
        }
    }

    /// Whether the folder's face shows over its servers.
    fn faces(&self) -> bool {
        match self.host.string("show_folder_icon").as_str() {
            "never" => false,
            "more_than_one" => self.open.len() > 1,
            _ => true,
        }
    }

    /// The folders in column order: the kept order restricted to the
    /// rail's folders, then the rest in the rail's order.
    fn ordered_folders(&self) -> Vec<&FolderInfo> {
        let mut out: Vec<&FolderInfo> = Vec::new();
        for id in &self.order {
            if let Some(folder) = self.folders.iter().find(|folder| &folder.id == id) {
                out.push(folder);
            }
        }
        for folder in &self.folders {
            if !out.iter().any(|held| held.id == folder.id) {
                out.push(folder);
            }
        }
        out
    }

    /// Move one folder in the kept order, as its menu row asked.
    fn move_folder(&mut self, folder: &str, up: bool) {
        let mut order: Vec<String> = self.ordered_folders().into_iter().map(|held| held.id.clone()).collect();
        if move_in(&mut order, folder, up) {
            self.order = order;
            io::save_order(&mut self.host, &self.order);
            self.draw();
        }
    }

    /// The column: every open folder's servers, in column order.
    fn entries(&self) -> Vec<ColumnEntry> {
        let mut entries = Vec::new();
        let separators = self.on("add_separators");
        for folder in self.ordered_folders() {
            if !self.open.contains(&folder.id) {
                continue;
            }
            if separators && !entries.is_empty() {
                entries.push(ColumnEntry::divider());
            }
            entries.push(ColumnEntry::folder(&folder.id));
        }
        entries
    }

    fn draw(&self) {
        if !self.on("sidebar") {
            io::clear_column();
            return;
        }
        let column = Column {
            items: self.entries(),
            folder_faces: Some(self.faces()),
            keep_open: None,
        };
        io::set_column(&column);
    }

    /// The count badge on each folder's tile, as ServerFolders shows how many
    /// servers a folder holds; taken off the folders that lost it.
    fn badge(&mut self) {
        let wanted: BTreeSet<String> = if self.on("show_count_badge") {
            self.folders.iter().map(|folder| folder.id.clone()).collect()
        } else {
            BTreeSet::new()
        };
        for gone in self.badged.difference(&wanted) {
            io::clear_badge(gone);
        }
        for folder in &self.folders {
            if !wanted.contains(&folder.id) {
                continue;
            }
            io::badge(&folder.id, folder.servers.len());
        }
        self.badged = wanted;
    }

    fn set_open(&mut self, folder: &str, open: bool) {
        if open {
            self.open.insert(folder.to_owned());
        } else {
            self.open.remove(folder);
        }
    }

    fn open_folder(&mut self, folder: &str, open: bool) {
        if self.open.contains(folder) == open {
            return;
        }
        if !open {
            self.closing.insert(folder.to_owned());
        }
        self.set_open(folder, open);
        io::open_folder(folder, open);
    }

    fn close_all(&mut self) {
        let open: Vec<String> = self.open.iter().cloned().collect();
        for folder in open {
            self.open_folder(&folder, false);
        }
    }

    /// TOGGLE_GUILD_FOLDER_EXPAND: a folder opened or closed, by the person,
    /// a theme's tree or this plugin.
    fn toggled(&mut self, folder: &str, open: bool) {
        self.set_open(folder, open);
        if !open {
            self.closing.remove(folder);
        } else if self.on("close_others") {
            let others: Vec<String> = self
                .open
                .iter()
                .filter(|held| held.as_str() != folder)
                .cloned()
                .collect();
            for other in others {
                self.open_folder(&other, false);
            }
        }
        self.draw();
    }

    /// CHANNEL_SELECT: the conversation's server changed.
    fn selected(&mut self, server: Option<&str>, dm: bool) {
        let server = server.map(str::to_owned);
        if server == self.last_server {
            return;
        }
        self.last_server = server.clone();
        match server {
            Some(server) => {
                let folder = self.folder_of(&server).map(|folder| folder.id.clone());
                match folder {
                    Some(folder) => {
                        let was_open = self.open.contains(&folder);
                        if self.on("force_open") && !was_open {
                            self.open_folder(&folder, true);
                        }
                        if self.on("close_server_folder") && was_open {
                            self.open_folder(&folder, false);
                        }
                    }
                    None => {
                        if self.on("close_all_folders") {
                            self.close_all();
                        }
                    }
                }
            }
            None => {
                if dm && self.on("close_all_home_button") {
                    self.close_all();
                }
            }
        }
        self.draw();
    }
}

/// What reaches the host, as no-ops off wasm so the unit tests run the
/// plugin's logic without a helper.
#[cfg(target_arch = "wasm32")]
mod io {
    use super::*;

    pub fn set_column(column: &Column) {
        let _ = yapfast_pdk::ui::set_column(column);
    }

    pub fn clear_column() {
        let _ = yapfast_pdk::ui::clear_column();
    }

    pub fn open_folder(folder: &str, open: bool) {
        let _ = yapfast_pdk::ui::open_folder(folder, open);
    }

    pub fn save_order(host: &mut Host, order: &[String]) {
        host.put(KEY_ORDER, &order.to_vec());
    }

    pub fn boolean(host: &Host, key: &str) -> bool {
        host.boolean(key)
    }

    /// The count badge on a folder's tile, as ServerFolders shows how many
    /// servers a folder holds.
    pub fn badge(folder: &str, count: usize) {
        let count = count.to_string();
        PlaceMark::folder(folder)
            .badge(kit::MemberBadge::new(&count, "muted"))
            .tooltip(&format!("{count} server(s)"))
            .send();
    }

    pub fn clear_badge(folder: &str) {
        kit::rail::clear(Spot::Folder, folder).post();
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod io {
    use super::*;

    pub fn set_column(_: &Column) {}
    pub fn clear_column() {}
    pub fn open_folder(_: &str, _: bool) {}
    pub fn save_order(_: &mut Host, _: &[String]) {}
    pub fn boolean(_: &Host, _: &str) -> bool {
        false
    }
    pub fn badge(_: &str, _: usize) {}
    pub fn clear_badge(_: &str) {}
}

impl Plugin for BetterFolders {
    fn activate(&mut self, _ctx: &Context<'_>, _activation: Activation) -> Result<()> {
        self.host.load(MANIFEST);
        self.host.read_all();
        self.order = clean_folders(self.host.get(KEY_ORDER).unwrap_or_default());
        self.ask_folders();
        self.draw();
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &Context<'_>) -> Result<Option<String>> {
        io::clear_column();
        for folder in std::mem::take(&mut self.badged) {
            io::clear_badge(&folder);
        }
        Ok(None)
    }

    fn answered(&mut self, ctx: &Context<'_>) {
        let answers = self.host.absorb(ctx);
        for (tag, reply) in &answers.replies {
            if tag == "folders" {
                self.take_folders(reply);
            }
        }
        if answers.touched() {
            self.draw();
            self.badge();
        }
    }

    fn event(&mut self, _ctx: &Context<'_>, event: Event) -> Result<()> {
        let payload: Value = event.payload().clone();
        match &event {
            Event::RoomSelected(_) => {
                let server = payload["server"].as_str().map(str::to_owned);
                let dm = payload["dm"].as_bool().unwrap_or(false);
                if payload["start"].as_bool() == Some(true) {
                    self.last_server = server;
                    return Ok(());
                }
                self.selected(server.as_deref(), dm);
            }
            Event::Other(_) => match event.kind() {
                EventKind::Other(name) if name == "folder_toggle" => {
                    let folder = payload["folder"].as_str().unwrap_or_default().to_owned();
                    let open = payload["open"].as_bool().unwrap_or(false);
                    if !folder.is_empty() {
                        self.toggled(&folder, open);
                    }
                }
                EventKind::Other(name) if name == "folders_change" => {
                    if let Some(entries) = kit::folders::changed(&payload) {
                        let (folders, open) = read_folders(&entries);
                        self.folders = folders;
                        // The rail's open set is told as `open` on each
                        // folder; keep what the toggles said otherwise.
                        if entries.iter().any(|entry| entry.folder.as_ref().is_some_and(|folder| folder.open.is_some())) {
                            self.open = open;
                        }
                        self.draw();
                        self.badge();
                    }
                }
                _ => {}
            },
            _ => {}
        }
        Ok(())
    }

    fn input(&mut self, _ctx: &Context<'_>, input: Input) {
        match input {
            // A click on a server or folder in the column does what the
            // rail's would; the column tells of it and nothing more is
            // needed. A folder menu row moves it in the column instead.
            Input::Menu { action, target } => match action.as_str() {
                "move_folder_up" => self.move_folder(&target, true),
                "move_folder_down" => self.move_folder(&target, false),
                _ => {}
            },
            _ => {}
        }
    }
}

yapfast_plugin!(BetterFolders);

#[cfg(test)]
mod tests {
    use super::*;
    use yapfast_pdk::discord::Folder;

    fn entries() -> Vec<RailEntry> {
        vec![
            RailEntry {
                folder: Some(Folder {
                    id: Some("discord-folder:1".into()),
                    name: Some("Work".into()),
                    colour: None,
                    open: Some(true),
                }),
                servers: vec!["10".into(), "11".into()],
            },
            RailEntry {
                folder: None,
                servers: vec!["20".into()],
            },
            RailEntry {
                folder: Some(Folder {
                    id: Some("discord-folder:2".into()),
                    name: None,
                    colour: Some("#ff8800".into()),
                    open: Some(false),
                }),
                servers: vec!["30".into()],
            },
        ]
    }

    fn plugin() -> BetterFolders {
        let (folders, open) = read_folders(&entries());
        BetterFolders {
            folders,
            open,
            ..BetterFolders::default()
        }
    }

    #[test]
    fn the_column_follows_the_kept_folder_order() {
        let mut plugin = plugin();
        plugin.open.insert("discord-folder:2".into());
        let listed: Vec<String> = plugin.entries().into_iter().filter_map(|entry| entry.id).collect();
        assert_eq!(listed, ["discord-folder:1", "discord-folder:2"]);
        // A moved order wins; folders it does not name keep rail order.
        plugin.order = vec!["discord-folder:2".into()];
        let listed: Vec<String> = plugin.entries().into_iter().filter_map(|entry| entry.id).collect();
        assert_eq!(listed, ["discord-folder:2", "discord-folder:1"]);
        // Moving it back down (the menu's other row) restores rail order.
        let mut ids: Vec<String> = plugin.ordered_folders().into_iter().map(|folder| folder.id.clone()).collect();
        assert!(move_in(&mut ids, "discord-folder:2", false));
        plugin.order = ids;
        let listed: Vec<String> = plugin.entries().into_iter().filter_map(|entry| entry.id).collect();
        assert_eq!(listed, ["discord-folder:1", "discord-folder:2"]);
        // Junk in a stored order never reaches the column.
        assert_eq!(
            clean_folders(vec!["nope".into(), "discord-folder:".into(), "discord-folder:1".into(), "discord-folder:1".into()]),
            ["discord-folder:1"]
        );
    }
}
