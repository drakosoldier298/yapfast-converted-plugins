//! Pinned Servers — a second server bar for Yapfast.
//!
//! The bar is the plugin column by the rail (`ui.set_column`, `ui.modify`).
//! A pinned server *moves* out of the main rail into the bar: the plugin
//! hides its rail tile (`ui.mark_place` with `hidden`, `ui.modify`) and
//! draws it in the bar as the plugin's own `item` tile — the server's icon
//! and name from `servers.list`, its mention count as the badge, its
//! unread dot. Unpinning it (from the server's header dropdown, once open)
//! clears the mark and the tile comes back in the rail.
//!
//! Item tiles rather than `server` entries, deliberately: a `server`
//! entry only renders when the window's rail list holds that server as a
//! top-level tile, which never happens for a server inside a closed
//! folder — the tile simply doesn't appear. An `item` tile renders
//! unconditionally, and its click (`column_click`, a gesture) opens the
//! server's last or first text channel with `discord.open_room`. The cost
//! is the rail's own furniture: no right-click menu on a bar tile (so
//! unpin/move live in the header dropdown) and badges that refresh when
//! the server list is re-read — on activation and on every room switch —
//! rather than live.
//!
//! Pinning is menu-only, by manifest: right-click a server icon, or open
//! its header dropdown, and choose *Pin to pinned bar* /
//! *Unpin from pinned bar* / *Move up/down in pinned bar*. The column API
//! has no drag (`Nothing in the column drags`) and no reorder input, so
//! the menu rows are the reorder gesture it offers.
//!
//! What must survive an eviction lives in `storage`: the pinned ids in
//! pin order (`pinned`), which of them are currently hidden from the
//! rail (`hidden_from_rail`), the last-open server (`current_server`),
//! each pinned server's last channel (`last_rooms`), and a snapshot of
//! `servers.list` (`server_snapshots`: name, icon, unread, mentions).
//! The bar and the rail marks are redrawn from storage on every
//! activation.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use yapfast_pdk::json::{json, Value};
use yapfast_pdk::prelude::*;

/// Pinned server ids, bare guilds, in the order they were pinned.
const KEY_PINNED: &str = "pinned";
/// The pinned ids currently hidden from the main rail by this plugin's
/// marks, so a draw can take back the marks of servers since unpinned.
const KEY_HIDDEN: &str = "hidden_from_rail";
/// The server of the open conversation, for the bar's highlight.
const KEY_CURRENT: &str = "current_server";
/// Each server's last opened room (`discord:<server>:<channel>`), so a
/// click on its bar tile opens where the person left off.
const KEY_LAST_ROOMS: &str = "last_rooms";
/// What `servers.list` last said about each server, by id.
const KEY_SNAPSHOTS: &str = "server_snapshots";

/// One server as the bar draws it, from the last `servers.list`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct ServerSnap {
    name: String,
    /// Its icon's `https://` address, when it has one a tile can show;
    /// none draws the name's initials instead.
    icon: Option<String>,
    unread: bool,
    mentions: u64,
}

#[derive(Default)]
struct PinnedServers {
    /// Deferred host calls in flight, by the call id each answer will
    /// carry. An instance holding one is not evicted under it.
    list_call: Option<u64>,
    seed_call: Option<u64>,
    open_call: Option<(u64, String)>,
}

// -- pure pin-list logic (host-free, so it is unit-tested below) -------------

/// Normalise one id as every surface sends a server: the bare guild.
fn bare(id: &str) -> String {
    discord::server_id(id).to_owned()
}

/// Clean a stored pin list: bare ids only, snowflakes only, first
/// occurrence wins, pin order kept.
fn clean_pins(raw: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in raw {
        let id = bare(&id);
        if discord::is_snowflake(&id) && !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Pin `id` at the end. Returns false when it was already there.
fn pin(pins: &mut Vec<String>, id: &str) -> bool {
    let id = bare(id);
    if !discord::is_snowflake(&id) || pins.contains(&id) {
        return false;
    }
    pins.push(id);
    true
}

/// Unpin `id`. Returns false when it was not pinned.
fn unpin(pins: &mut Vec<String>, id: &str) -> bool {
    let id = bare(id);
    match pins.iter().position(|p| p == &id) {
        Some(pos) => {
            pins.remove(pos);
            true
        }
        None => false,
    }
}

/// Move `id` one step toward the front (`up = true`) or the back.
/// Returns false when it is not pinned or already at that end.
fn move_pin(pins: &mut Vec<String>, id: &str, up: bool) -> bool {
    let id = bare(id);
    let Some(pos) = pins.iter().position(|p| p == &id) else {
        return false;
    };
    if up {
        if pos == 0 {
            return false;
        }
        pins.swap(pos, pos - 1);
    } else {
        if pos + 1 >= pins.len() {
            return false;
        }
        pins.swap(pos, pos + 1);
    }
    true
}

/// The server a `room_selected` event names: its payload's `server` when
/// it carries one, else the room's guild; none for a DM or junk.
fn server_of(room: Option<&str>, payload: &Value) -> Option<String> {
    if let Some(server) = payload.get("server").and_then(Value::as_str) {
        let server = bare(server);
        if discord::is_snowflake(&server) {
            return Some(server);
        }
    }
    let (server, _) = discord::room_parts(room?)?;
    discord::is_snowflake(server).then(|| server.to_owned())
}

/// A mention count as a tile badge shows it: nothing at none, the count
/// up to 99, then `99+` as the rail caps its own.
fn badge_text(mentions: u64) -> Option<String> {
    match mentions {
        0 => None,
        1..=99 => Some(mentions.to_string()),
        _ => Some("99+".to_owned()),
    }
}

/// How welcome a room kind is as the room a bar click opens: text first,
/// then the readable kinds, then an older build's empty kind. Voice,
/// stage, categories, threads and DMs never open a conversation here.
fn room_rank(kind: &str) -> Option<u8> {
    match kind {
        "text" => Some(0),
        "announcement" => Some(1),
        "forum" | "media" | "rules" => Some(2),
        "" => Some(3),
        _ => None,
    }
}

/// One room out of a `rooms.list`-shaped answer: its full room id and
/// how welcome it is to open, for `server` only.
fn room_candidate(value: &Value, server: &str) -> Option<(u8, String)> {
    let room_of = value.get("server").and_then(Value::as_str).map(bare);
    if room_of.as_deref() != Some(server) {
        return None;
    }
    if value.get("dm").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let rank = room_rank(value.get("kind").and_then(Value::as_str).unwrap_or(""))?;
    let raw = value.get("id").and_then(Value::as_str)?;
    let full = if raw.starts_with("discord:") {
        raw.to_owned()
    } else if discord::is_snowflake(raw) {
        format!("discord:{server}:{raw}")
    } else {
        return None;
    };
    Some((rank, full))
}

/// The room a click on `server`'s tile opens: the best-ranked readable
/// room `rooms.list` offers for it, first at equal rank.
fn pick_room(value: &Value, server: &str) -> Option<String> {
    let list = value.as_array()?;
    let mut best: Option<(u8, String)> = None;
    for room in list {
        if let Some((rank, id)) = room_candidate(room, server) {
            if best.as_ref().is_none_or(|(have, _)| rank < *have) {
                best = Some((rank, id));
            }
        }
    }
    best.map(|(_, id)| id)
}

/// A seed of first-readable-room per server, for tiles never opened yet.
fn seed_rooms(value: &Value) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let Some(list) = value.as_array() else {
        return out;
    };
    let mut best: BTreeMap<String, (u8, String)> = BTreeMap::new();
    for room in list {
        let Some(server) = room.get("server").and_then(Value::as_str).map(bare) else {
            continue;
        };
        if let Some((rank, id)) = room_candidate(room, &server) {
            match best.get(&server) {
                Some((have, _)) if rank >= *have => {}
                _ => {
                    best.insert(server, (rank, id));
                }
            }
        }
    }
    out.extend(best.into_iter().map(|(server, (_, id))| (server, id)));
    out
}

/// A count out of a `servers.list` entry, as a number or a boolean.
fn count_of(value: Option<&Value>) -> u64 {
    match value {
        Some(v) => v
            .as_u64()
            .unwrap_or_else(|| u64::from(v.as_bool().unwrap_or(false))),
        None => 0,
    }
}

/// Server snapshots out of a `servers.list` answer: id, name, icon,
/// unread and mentions per entry, tolerating extra or missing fields.
fn snapshots_from_list(value: &Value) -> BTreeMap<String, ServerSnap> {
    let mut out = BTreeMap::new();
    let Some(list) = value.as_array() else {
        return out;
    };
    for entry in list {
        let Some(id) = entry
            .get("id")
            .or_else(|| entry.get("server"))
            .and_then(Value::as_str)
            .map(bare)
        else {
            continue;
        };
        if !discord::is_snowflake(&id) {
            continue;
        }
        let icon = entry
            .get("icon")
            .and_then(Value::as_str)
            .filter(|url| url.starts_with("https://"))
            .map(str::to_owned);
        out.insert(
            id,
            ServerSnap {
                name: entry
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                icon,
                unread: count_of(entry.get("unread")) > 0,
                mentions: count_of(entry.get("mentions")),
            },
        );
    }
    out
}

// -- storage -----------------------------------------------------------------

fn read_pins() -> Vec<String> {
    let raw: Vec<String> = storage::get::<Vec<String>>(KEY_PINNED)
        .unwrap_or(None)
        .unwrap_or_default();
    clean_pins(raw)
}

fn save_pins(pins: &[String]) {
    if let Err(e) = storage::set(KEY_PINNED, &pins) {
        log::error(format!("pinned-servers: saving pins failed: {e}"));
    }
}

fn read_hidden() -> Vec<String> {
    let raw: Vec<String> = storage::get::<Vec<String>>(KEY_HIDDEN)
        .unwrap_or(None)
        .unwrap_or_default();
    clean_pins(raw)
}

fn read_current() -> Option<String> {
    storage::get::<String>(KEY_CURRENT)
        .unwrap_or(None)
        .filter(|s| discord::is_snowflake(s))
}

fn read_snapshots() -> BTreeMap<String, ServerSnap> {
    storage::get::<BTreeMap<String, ServerSnap>>(KEY_SNAPSHOTS)
        .unwrap_or(None)
        .unwrap_or_default()
}

fn read_last_rooms() -> BTreeMap<String, String> {
    storage::get::<BTreeMap<String, String>>(KEY_LAST_ROOMS)
        .unwrap_or(None)
        .unwrap_or_default()
}

fn remember_room(server: &str, room: &str) {
    if server.is_empty() || room.is_empty() {
        return;
    }
    let mut last = read_last_rooms();
    if last.get(server).map(String::as_str) == Some(room) {
        return;
    }
    last.insert(server.to_owned(), room.to_owned());
    if let Err(e) = storage::set(KEY_LAST_ROOMS, &last) {
        log::info(format!("pinned-servers: remembering a room failed: {e}"));
    }
}

/// A server's display label for a tile or toast: its snapshot's name,
/// else its id.
fn label_for(id: &str, snaps: &BTreeMap<String, ServerSnap>) -> String {
    snaps
        .get(id)
        .map(|snap| snap.name.clone())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| id.to_owned())
}

fn toast(text: &str) {
    // A slot of the plugin's own: no capability, and the call answers at
    // once. A failure here only costs the feedback line.
    if let Err(e) = call::ok(method::UI_TOAST, json!({ "text": text, "icon": "pin" })) {
        log::info(format!("pinned-servers: toast failed: {e}"));
    }
}

// -- the bar and the rail marks ----------------------------------------------

/// Hide exactly the pinned servers on the main rail, and take back the
/// marks of any since unpinned. Re-sent on every draw, so an activation
/// after the plugin was turned off (which took its marks with it) still
/// ends with the right tiles hidden; the stored set is only the record
/// of what to clear when a server leaves the bar.
fn sync_hidden(pins: &[String]) {
    for id in pins {
        let mark = places::Mark::on(places::Place::Server, id.clone()).hidden(true);
        if let Err(e) = mark.send() {
            log::info(format!("pinned-servers: hiding {id} on the rail: {e}"));
        }
    }
    for id in read_hidden().iter().filter(|id| !pins.contains(id)) {
        if let Err(e) = places::clear(Some(places::Place::Server), Some(id)) {
            log::info(format!("pinned-servers: unhiding {id} on the rail: {e}"));
        }
    }
    let _ = storage::set(KEY_HIDDEN, &pins);
}

/// Draw the bar from storage: one `item` tile per pin, in pin order,
/// with that server's icon, name, badge and dot from the last snapshot.
/// With nothing pinned the column is cleared, so it takes no room.
fn draw() {
    let pins = read_pins();
    sync_hidden(&pins);
    if pins.is_empty() {
        match ui::clear_column() {
            Ok(()) => {}
            Err(e) => log::info(format!("pinned-servers: clearing the column: {e}")),
        }
        return;
    }
    let current = read_current();
    let snaps = read_snapshots();
    let items: Vec<ui::ColumnEntry> = pins
        .iter()
        .map(|id| {
            let snap = snaps.get(id);
            let mut entry = ui::ColumnEntry::item(id.clone(), label_for(id, &snaps));
            entry.icon = snap.and_then(|s| s.icon.clone());
            entry.badge = snap.and_then(|s| badge_text(s.mentions));
            entry.unread = snap.is_some_and(|s| s.unread);
            entry.selected = current.as_deref() == Some(id.as_str());
            entry.tooltip = Some(label_for(id, &snaps));
            entry
        })
        .collect();
    match ui::set_column(&ui::Column {
        items,
        folder_faces: None,
        keep_open: Some(false),
    }) {
        Ok(()) => {}
        Err(e) => log::error(format!("pinned-servers: drawing the bar failed: {e}")),
    }
}

/// Refresh the snapshot cache from `servers.list`. The call may answer
/// at once or later; either way it only decorates tiles — pinning needs
/// nothing but the id.
fn kick_snapshot(plugin: &mut PinnedServers) {
    if plugin.list_call.is_some() {
        return;
    }
    match call::send(method::SERVERS_LIST, json!({})) {
        Ok(HostReturn::Ok(value)) => store_snapshots(&value),
        Ok(HostReturn::Pending { tag }) => {
            plugin.list_call = tag.parse::<u64>().ok();
            if plugin.list_call.is_none() {
                log::info(format!(
                    "pinned-servers: servers.list pending under an unparseable tag: {tag}"
                ));
            }
        }
        Ok(other) => log::info(format!("pinned-servers: servers.list skipped: {other:?}")),
        Err(e) => log::info(format!("pinned-servers: servers.list failed: {e}")),
    }
}

fn store_snapshots(value: &Value) {
    let snaps = snapshots_from_list(value);
    if snaps.is_empty() {
        return;
    }
    if let Err(e) = storage::set(KEY_SNAPSHOTS, &snaps) {
        log::error(format!("pinned-servers: saving snapshots failed: {e}"));
        return;
    }
    draw();
}

/// Seed first-channel-per-server from `rooms.list`, for tiles whose
/// server has not been opened since the plugin started. Never
/// overwrites a room the person actually visited.
fn kick_seed(plugin: &mut PinnedServers) {
    if plugin.seed_call.is_some() {
        return;
    }
    match call::send(method::ROOMS_LIST, json!({ "limit": 200 })) {
        Ok(HostReturn::Ok(value)) => merge_seed(&value),
        Ok(HostReturn::Pending { tag }) => {
            plugin.seed_call = tag.parse::<u64>().ok();
        }
        Ok(other) => log::info(format!("pinned-servers: rooms.list skipped: {other:?}")),
        Err(e) => log::info(format!("pinned-servers: rooms.list failed: {e}")),
    }
}

fn merge_seed(value: &Value) {
    let seeds = seed_rooms(value);
    if seeds.is_empty() {
        return;
    }
    let mut last = read_last_rooms();
    let mut changed = false;
    for (server, room) in seeds {
        if !last.contains_key(&server) {
            last.insert(server, room);
            changed = true;
        }
    }
    if changed {
        let _ = storage::set(KEY_LAST_ROOMS, &last);
    }
}

/// Open `room` as a click on its tile does. The click behind the item
/// is the gesture `discord.open_room` needs; a deferred answer (busy
/// host) is tried once more from `answered`, still inside that gesture.
fn open_room_now(room: &str, server: &str) {
    match call::send(method::DISCORD_OPEN_ROOM, json!({ "room": room })) {
        Ok(HostReturn::Ok(_)) => {
            remember_room(server, room);
        }
        Ok(HostReturn::Denied { reason }) => {
            let label = label_for(server, &read_snapshots());
            toast(&format!("Couldn't open {label}: {reason}"));
            log::info(format!("pinned-servers: opening {room} refused: {reason}"));
        }
        Ok(other) => log::info(format!("pinned-servers: opening {room}: {other:?}")),
        Err(e) => log::info(format!("pinned-servers: opening {room} failed: {e}")),
    }
}

/// A click on `server`'s tile: open its last channel, or look one up.
fn open_pinned(plugin: &mut PinnedServers, server: &str) {
    if let Some(room) = read_last_rooms().get(server).cloned() {
        open_room_now(&room, server);
        return;
    }
    match call::send(method::ROOMS_LIST, json!({ "limit": 200 })) {
        Ok(HostReturn::Ok(value)) => match pick_room(&value, server) {
            Some(room) => open_room_now(&room, server),
            None => {
                let label = label_for(server, &read_snapshots());
                toast(&format!("No readable channel found for {label} yet"));
            }
        },
        Ok(HostReturn::Pending { tag }) => {
            plugin.open_call = tag.parse::<u64>().ok().map(|call| (call, server.to_owned()));
        }
        Ok(other) => log::info(format!("pinned-servers: rooms.list for {server}: {other:?}")),
        Err(e) => log::info(format!("pinned-servers: rooms.list for {server} failed: {e}")),
    }
}

// -- handlers ----------------------------------------------------------------

impl Plugin for PinnedServers {
    fn activate(&mut self, _ctx: &Context<'_>, _activation: Activation) -> Result<()> {
        // The bar and the rail marks are redrawn from storage on every
        // activation, including the one that follows an eviction — and
        // the one after the plugin was turned off, which took its marks
        // with it.
        draw();
        kick_snapshot(self);
        kick_seed(self);
        Ok(())
    }

    fn answered(&mut self, ctx: &Context<'_>) {
        if let Some(waiting) = self.list_call {
            for result in ctx.results().iter().filter(|r| r.call == waiting) {
                self.list_call = None;
                match &result.answer {
                    HostReturn::Ok(value) => store_snapshots(value),
                    other => log::info(format!(
                        "pinned-servers: servers.list answered {other:?}"
                    )),
                }
            }
        }
        if let Some(waiting) = self.seed_call {
            for result in ctx.results().iter().filter(|r| r.call == waiting) {
                self.seed_call = None;
                if let HostReturn::Ok(value) = &result.answer {
                    merge_seed(value);
                }
            }
        }
        if let Some((waiting, server)) = self.open_call.clone() {
            for result in ctx.results().iter().filter(|r| r.call == waiting) {
                self.open_call = None;
                match &result.answer {
                    HostReturn::Ok(value) => match pick_room(value, &server) {
                        Some(room) => open_room_now(&room, &server),
                        None => {
                            let label = label_for(&server, &read_snapshots());
                            toast(&format!("No readable channel found for {label} yet"));
                        }
                    },
                    other => log::info(format!(
                        "pinned-servers: rooms.list for {server} answered {other:?}"
                    )),
                }
            }
        }
    }

    fn event(&mut self, _ctx: &Context<'_>, event: Event) -> Result<()> {
        match &event {
            Event::RoomSelected(envelope) => {
                let Some(server) = server_of(envelope.room.as_deref(), &envelope.payload)
                else {
                    return Ok(());
                };
                if let Some(room) = envelope
                    .room
                    .as_deref()
                    .or_else(|| envelope.payload.get("id").and_then(Value::as_str))
                {
                    remember_room(&server, room);
                }
                if read_current().as_deref() != Some(server.as_str()) {
                    if let Err(e) = storage::set(KEY_CURRENT, &server) {
                        log::info(format!("pinned-servers: remembering the open server: {e}"));
                    }
                }
                // Badges follow the switch: the opened server's mentions
                // clear, others' counts are re-read with the snapshot.
                kick_snapshot(self);
                draw();
            }
            Event::Other(envelope) => match envelope.kind {
                EventKind::AccountReady => {
                    kick_snapshot(self);
                    kick_seed(self);
                }
                EventKind::Other(ref kind) if kind == "server_remove" => {
                    forget_server(envelope);
                }
                EventKind::Other(ref kind) if kind == "server_join" => kick_snapshot(self),
                _ => {}
            },
            _ => {}
        }
        Ok(())
    }

    fn input(&mut self, _ctx: &Context<'_>, input: Input) {
        match &input {
            Input::Menu { action, target } => {
                let id = bare(target);
                if !discord::is_snowflake(&id) {
                    return;
                }
                apply_menu(action, &id);
            }
            Input::ColumnClick { entry, id } if entry == "item" => {
                let server = bare(id);
                if discord::is_snowflake(&server) {
                    open_pinned(self, &server);
                }
            }
            _ => {}
        }
    }
}

/// One menu choice: pin, unpin, or reorder, then redraw and say what
/// happened. The manifest's rows are fixed labels, so both pin and
/// unpin always show; choosing the one that changes nothing says so.
fn apply_menu(action: &str, id: &str) {
    let mut pins = read_pins();
    let label = label_for(id, &read_snapshots());
    let message = match action {
        "pin_server" => {
            if pin(&mut pins, id) {
                format!("Pinned {label} to the pinned bar")
            } else {
                format!("{label} is already in the pinned bar")
            }
        }
        "unpin_server" => {
            if unpin(&mut pins, id) {
                format!("Unpinned {label} from the pinned bar")
            } else {
                format!("{label} is not in the pinned bar")
            }
        }
        "move_up" | "move_down" => {
            if !pins.contains(&bare(id)) {
                format!("{label} is not in the pinned bar — pin it first")
            } else if move_pin(&mut pins, id, action == "move_up") {
                format!(
                    "Moved {label} {} in the pinned bar",
                    if action == "move_up" { "up" } else { "down" }
                )
            } else {
                format!(
                    "{label} is already at the {} of the pinned bar",
                    if action == "move_up" { "top" } else { "bottom" }
                )
            }
        }
        _ => return,
    };
    save_pins(&pins);
    draw();
    toast(&message);
}

/// A server left the account: take it out of the bar, the snapshots and
/// the room memory. The redraw takes its rail mark back with it.
fn forget_server(envelope: &yapfast_pdk::event::Envelope) {
    let Some(server) = envelope
        .payload
        .get("server")
        .and_then(Value::as_str)
        .map(bare)
    else {
        return;
    };
    let mut pins = read_pins();
    let was_pinned = unpin(&mut pins, &server);
    if was_pinned {
        save_pins(&pins);
    }
    let mut snaps = read_snapshots();
    if snaps.remove(&server).is_some() {
        let _ = storage::set(KEY_SNAPSHOTS, &snaps);
    }
    let mut last = read_last_rooms();
    if last.remove(&server).is_some() {
        let _ = storage::set(KEY_LAST_ROOMS, &last);
    }
    if read_current().as_deref() == Some(server.as_str()) {
        let _ = storage::delete(KEY_CURRENT);
    }
    if was_pinned {
        draw();
        log::info(format!("pinned-servers: unpinned {server} (server left)"));
    }
}

yapfast_plugin!(PinnedServers);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_are_bare_snowflakes_in_pin_order() {
        assert!(pin(&mut vec![], "111111111111111111"));
        let mut pins = vec!["111111111111111111".to_owned()];
        // A repeat pin changes nothing; the discord: shape is the same id.
        assert!(!pin(&mut pins, "111111111111111111"));
        assert!(!pin(&mut pins, "discord:111111111111111111"));
        assert!(pin(&mut pins, "222222222222222222"));
        assert_eq!(
            pins,
            vec![
                "111111111111111111".to_owned(),
                "222222222222222222".to_owned()
            ]
        );
        // Junk never pins.
        assert!(!pin(&mut pins, "general"));
        assert!(!pin(&mut pins, ""));
    }

    #[test]
    fn unpin_and_move_keep_the_rest_in_place() {
        let mut pins = vec![
            "111111111111111111".to_owned(),
            "222222222222222222".to_owned(),
            "333333333333333333".to_owned(),
        ];
        assert!(!move_pin(&mut pins, "111111111111111111", true));
        assert!(move_pin(&mut pins, "111111111111111111", false));
        assert_eq!(pins[1], "111111111111111111");
        assert!(move_pin(&mut pins, "111111111111111111", false));
        assert_eq!(pins[2], "111111111111111111");
        assert!(!move_pin(&mut pins, "111111111111111111", false));
        assert!(!move_pin(&mut pins, "999999999999999999", true));
        assert!(unpin(&mut pins, "discord:222222222222222222"));
        assert!(!unpin(&mut pins, "222222222222222222"));
        assert_eq!(pins.len(), 2);
    }

    #[test]
    fn a_stored_list_is_cleaned_on_read() {
        let cleaned = clean_pins(vec![
            "discord:111111111111111111".to_owned(),
            "111111111111111111".to_owned(),
            "junk".to_owned(),
            "222222222222222222".to_owned(),
        ]);
        assert_eq!(
            cleaned,
            vec![
                "111111111111111111".to_owned(),
                "222222222222222222".to_owned()
            ]
        );
    }

    #[test]
    fn the_open_room_names_its_server_and_a_dm_does_not() {
        assert_eq!(
            server_of(Some("discord:111111111111111111:222"), &json!({})),
            Some("111111111111111111".to_owned())
        );
        assert_eq!(
            server_of(
                Some("discord:@me:222"),
                &json!({ "server": "111111111111111111" })
            ),
            Some("111111111111111111".to_owned())
        );
        assert_eq!(server_of(Some("discord:@me:222"), &json!({})), None);
        assert_eq!(server_of(None, &json!({})), None);
    }

    #[test]
    fn a_badge_caps_like_the_rail() {
        assert_eq!(badge_text(0), None);
        assert_eq!(badge_text(7).as_deref(), Some("7"));
        assert_eq!(badge_text(99).as_deref(), Some("99"));
        assert_eq!(badge_text(150).as_deref(), Some("99+"));
    }

    #[test]
    fn opening_a_tile_prefers_a_text_room_of_that_server() {
        let rooms = json!([
            { "id": "discord:111111111111111111:900", "server": "111111111111111111", "kind": "voice" },
            { "id": "discord:111111111111111111:901", "server": "111111111111111111", "kind": "text" },
            { "id": "discord:111111111111111111:902", "server": "111111111111111111", "kind": "announcement" },
            { "id": "discord:222222222222222222:903", "server": "222222222222222222", "kind": "text" },
            { "id": "discord:@me:904", "server": "@me", "kind": "dm", "dm": true },
        ]);
        assert_eq!(
            pick_room(&rooms, "111111111111111111").as_deref(),
            Some("discord:111111111111111111:901")
        );
        // A bare channel id composes with the server it was listed under.
        let bare = json!([{ "id": "905", "server": "111111111111111111", "kind": "text" }]);
        assert_eq!(
            pick_room(&bare, "111111111111111111").as_deref(),
            Some("discord:111111111111111111:905")
        );
        assert_eq!(pick_room(&rooms, "333333333333333333"), None);
        let seeds = seed_rooms(&rooms);
        assert_eq!(
            seeds.get("111111111111111111").map(String::as_str),
            Some("discord:111111111111111111:901")
        );
        assert_eq!(seeds.get("@me"), None);
    }

    #[test]
    fn snapshots_come_out_of_a_server_list() {
        let snaps = snapshots_from_list(&json!([
            {
                "id": "111111111111111111", "name": "Ada's place",
                "icon": "https://cdn.discordapp.com/icons/1/a.png",
                "unread": 3, "mentions": 2
            },
            {
                "id": "222222222222222222", "name": "Games",
                "icon": "a1b2c3", "unread": 0, "mentions": 0
            },
            { "id": "not-a-server", "name": "junk id" },
        ]));
        let ada = snaps.get("111111111111111111").expect("a snapshot");
        assert_eq!(ada.name, "Ada's place");
        assert_eq!(
            ada.icon.as_deref(),
            Some("https://cdn.discordapp.com/icons/1/a.png")
        );
        assert!(ada.unread && ada.mentions == 2);
        let games = snaps.get("222222222222222222").expect("a snapshot");
        // A non-https icon never reaches a tile.
        assert_eq!(games.icon, None);
        assert_eq!(snaps.len(), 2);
    }
}
